//! node.toml, this machine's own settings (`~/.config/pointman/node.toml`; `node.*` on the command line,
//! `pointman config set node.<key>`): `[keep_awake]` (awake/, MB-577, MB-781) and the disk's two lines
//! (health/disk.rs, MB-746). Its keys are NodeSettings's (proto/pointman/v1/node_settings.proto, MB-780): each one's
//! name, kind, default, limits and notes come from that message's descriptor ([`keys`]). A message field is a table
//! of the file (`[keep_awake]`) whose fields are keys under it (`keep_awake.mode`), and a list of messages a list of
//! tables (`[[keep_awake.windows]]`). [`NodeToml`] and the structs under it have a field for each, which a test holds
//! them to. It's read whole each time it's looked at, and written whole, each key with its notes, so setting one
//! keeps the others. A key it doesn't know is an error, so a typo isn't quietly a default.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use buffa::ExtensionSet;
use buffa_descriptor::generated::descriptor::field_descriptor_proto::{Label, Type};
use buffa_descriptor::generated::descriptor::{DescriptorProto, FileDescriptorProto};
use buffa_descriptor::{ReflectMessage, Value as Reflected};
use serde::{Deserialize, Serialize};

use crate::cli::doors;
use crate::types::pointman::v1::__buffa::ext;

pub const FILE: &str = "node.toml";

/// Where node.toml's keys are defined: NodeSettings, in this file of proto/.
const PROTO: &str = "pointman/v1/node_settings.proto";
const MESSAGE: &str = ".pointman.v1.NodeSettings";

/// `$XDG_CONFIG_HOME/pointman/node.toml`, else `~/.config/pointman/node.toml`.
pub fn path() -> PathBuf {
    crate::config::config_dir().join(FILE)
}

/// node.toml as the node reads it: None (or empty) is a key left at its default. A field for each of
/// NodeSettings's, by its name and of its kind; a table of the file is a struct of its own.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodeToml {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_warn_gb: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_fail_gb: Option<f64>,
    #[serde(default, skip_serializing_if = "KeepAwakeToml::is_empty")]
    pub keep_awake: KeepAwakeToml,
}

/// `[keep_awake]`: KeepAwake's fields.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct KeepAwakeToml {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// As written: `10m`, `1h30m`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linger: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WindowToml>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_battery: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_below_percent: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionToml>,
}

impl KeepAwakeToml {
    fn is_empty(&self) -> bool {
        *self == KeepAwakeToml::default()
    }
}

/// KeepAwake.Mode, as the file writes it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Working,
    Always,
    Schedule,
}

/// KeepAwake.Weekday, as the file writes it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

/// `[[keep_awake.windows]]`: KeepAwake.Window's fields.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WindowToml {
    pub days: Vec<Weekday>,
    pub from: String,
    pub to: String,
}

/// `[keep_awake.session]`: KeepAwake.Session's fields. `awake` must be written: the proto's false (let it sleep)
/// isn't left for a forgotten line to mean.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SessionToml {
    pub awake: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<toml::value::Datetime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// One of its keys, as `pointman config` lists it and the file's notes say it: a field of NodeSettings, or of a
/// message under it.
pub struct Key {
    /// Its name in the file and after `node.`: `disk_warn_gb`, `keep_awake.mode`; a field of each item of a list
    /// is `keep_awake.windows[].from`.
    pub name: String,
    /// `bool`, `number`, `integer`, `enum`, `duration`, `datetime`, `handle`, `string`, or `list` (of tables).
    pub kind: &'static str,
    /// Its `(pointman.v1.setting).default`, as the proto writes it ("" for none).
    pub default: String,
    /// An enum's values, as the file writes them (`off`, `working`, …).
    pub values: Vec<String>,
    /// What it takes, in words: `true or false`, `GB, 0 or more`.
    pub takes: String,
    /// The notes above its line in the file, each line of them: its field's comment.
    pub notes: Vec<String>,
    /// A number's least and greatest (buf.validate's `gte` and `lte`), and whether it must be finite.
    pub min: Option<f64>,
    pub max: Option<f64>,
    finite: bool,
    /// A string's most characters, and the pattern it matches (buf.validate's `max_len`, `pattern`); a list's
    /// fewest items (`min_items`).
    max_len: Option<u64>,
    pattern: Option<String>,
    min_items: Option<u64>,
    /// A number's unit, from its name: `…_gb` is in GB, `…_percent` a percent.
    unit: Option<&'static str>,
    /// The table it's in (`keep_awake`, "" for none), and its name there (`mode`).
    pub table: String,
    pub leaf: String,
    /// A field of each item of a list (`keep_awake.windows[].days`): written in each, not set on its own.
    pub item: bool,
}

/// A table of the file: a message field of NodeSettings, or of one under it.
pub struct Table {
    /// `keep_awake`, `keep_awake.session`.
    pub name: String,
    /// The notes above its `[name]`: its field's comment.
    pub notes: Vec<String>,
}

struct Walked {
    keys: Vec<Key>,
    tables: Vec<Table>,
}

fn walked() -> &'static Walked {
    static WALKED: OnceLock<Walked> = OnceLock::new();
    WALKED.get_or_init(|| {
        let pool = crate::types::pool();
        let file = pool.file_by_name(PROTO).unwrap_or_else(|| panic!("{PROTO} is built in"));
        let (msg, at) = message(file, MESSAGE).unwrap_or_else(|| panic!("{PROTO} has {MESSAGE}"));
        let mut out = Walked { keys: vec![], tables: vec![] };
        walk(file, msg, &at, "", false, &mut out);
        out
    })
}

/// node.toml's keys: NodeSettings's fields in their order, a table's after the field that is it, read once from the
/// descriptors built in (types.rs).
pub fn keys() -> &'static [Key] {
    &walked().keys
}

/// node.toml's tables, in their order.
pub fn tables() -> &'static [Table] {
    &walked().tables
}

/// A message of node_settings.proto by its full name (`.pointman.v1.KeepAwake.Session`), with its path in the file's
/// source info, which its comments are found by.
fn message<'a>(file: &'a FileDescriptorProto, full: &str) -> Option<(&'a DescriptorProto, Vec<i32>)> {
    fn find<'a>(
        msgs: &'a [DescriptorProto],
        scope: &str,
        at: &[i32],
        tag: i32,
        full: &str,
    ) -> Option<(&'a DescriptorProto, Vec<i32>)> {
        for (i, m) in msgs.iter().enumerate() {
            let name = format!("{scope}.{}", m.name.as_deref().unwrap_or_default());
            let path: Vec<i32> = at.iter().copied().chain([tag, i as i32]).collect();
            if name == full {
                return Some((m, path));
            }
            if let Some(found) = find(&m.nested_type, &name, &path, 3, full) {
                return Some(found);
            }
        }
        None
    }
    find(&file.message_type, &format!(".{}", file.package.as_deref().unwrap_or_default()), &[], 4, full)
}

/// An enum of node_settings.proto's values by its full name, as the file writes them: `MODE_OFF` is `off`, and the
/// zero value (`MODE_UNSPECIFIED`) none.
fn enum_values(file: &FileDescriptorProto, full: &str) -> Vec<String> {
    let (scope, name) = full.rsplit_once('.').unwrap_or_else(|| panic!("{full}: an enum's full name"));
    let enums = match message(file, scope) {
        Some((m, _)) => &m.enum_type,
        None => &file.enum_type,
    };
    let e =
        enums.iter().find(|e| e.name.as_deref() == Some(name)).unwrap_or_else(|| panic!("{PROTO} has the enum {full}"));
    let prefix = format!("{}_", upper_snake(name));
    e.value
        .iter()
        .filter(|v| v.number.unwrap_or_default() != 0)
        .map(|v| {
            let n = v.name.as_deref().unwrap_or_default();
            n.strip_prefix(&prefix).unwrap_or_else(|| panic!("{n}: {name}'s values start {prefix}")).to_lowercase()
        })
        .collect()
}

/// `Weekday` is `WEEKDAY`, `KeepAwake` `KEEP_AWAKE`.
fn upper_snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

/// The comment at `path` in the file's source info, each line of it.
fn comment(file: &FileDescriptorProto, path: &[i32]) -> Vec<String> {
    file.source_code_info
        .location
        .iter()
        .find(|l| l.path == path)
        .and_then(|l| l.leading_comments.as_deref())
        .map(|c| c.lines().map(|l| l.strip_prefix(' ').unwrap_or(l).trim_end().to_string()).collect())
        .unwrap_or_default()
}

/// A message's fields as keys under `prefix`, its message fields as tables (and their fields under them), a list of
/// messages as one key whose items' fields follow it.
fn walk(file: &FileDescriptorProto, msg: &DescriptorProto, at: &[i32], prefix: &str, item: bool, out: &mut Walked) {
    let pool = crate::types::pool();
    let table = prefix.trim_end_matches('.').trim_end_matches("[]").to_string();
    for (i, f) in msg.field.iter().enumerate() {
        let leaf = f.name.clone().unwrap_or_default();
        let name = format!("{prefix}{leaf}");
        let path: Vec<i32> = at.iter().copied().chain([2, i as i32]).collect();
        let notes = comment(file, &path);
        let options = f.options.as_option();
        let default = options.and_then(|o| o.extension(&ext::SETTING)).map(|s| s.default).unwrap_or_default();
        let type_name = f.type_name.as_deref().unwrap_or_default();
        let repeated = f.label == Some(Label::LABEL_REPEATED);
        let mut values = vec![];
        let (kind, unit) = match (f.r#type, type_name) {
            (Some(Type::TYPE_MESSAGE), ".google.protobuf.Duration") => ("duration", None),
            (Some(Type::TYPE_MESSAGE), ".google.protobuf.Timestamp") => ("datetime", None),
            (Some(Type::TYPE_MESSAGE), ".pointman.v1.MemberRef") => ("handle", None),
            (Some(Type::TYPE_MESSAGE), nested) => {
                let (m, mpath) = message(file, nested).unwrap_or_else(|| panic!("{name}: {nested} is in {PROTO}"));
                if repeated {
                    let rules = rules(&name, options.and_then(|o| doors::option(pool, o, "buf.validate.field")));
                    let takes = format!("{} tables, each with {}", name, fields_of(m));
                    out.keys.push(make_key(
                        name.clone(),
                        "list",
                        default,
                        values,
                        takes,
                        notes,
                        rules,
                        None,
                        &table,
                        leaf,
                        item,
                    ));
                    walk(file, m, &mpath, &format!("{name}[]."), true, out);
                } else {
                    out.tables.push(Table { name: name.clone(), notes });
                    walk(file, m, &mpath, &format!("{name}."), item, out);
                }
                continue;
            }
            (Some(Type::TYPE_ENUM), e) => {
                values = enum_values(file, e);
                (if repeated { "enums" } else { "enum" }, None)
            }
            (Some(Type::TYPE_BOOL), _) => ("bool", None),
            (Some(Type::TYPE_DOUBLE), _) => ("number", name.ends_with("_gb").then_some("GB")),
            (Some(Type::TYPE_UINT32), _) => ("integer", name.ends_with("_percent").then_some("percent")),
            (Some(Type::TYPE_STRING), _) => ("string", None),
            _ => panic!("node.toml's {name}: a kind the reader doesn't take"),
        };
        let mut rules = rules(&name, options.and_then(|o| doors::option(pool, o, "buf.validate.field")));
        if kind == "integer" {
            rules.min.get_or_insert(0.0); // a uint32's
        }
        let takes = takes(kind, unit, &values, &rules);
        out.keys.push(make_key(name, kind, default, values, takes, notes, rules, unit, &table, leaf, item));
    }
}

/// A list's items' fields, in words: `days, from and to`.
fn fields_of(m: &DescriptorProto) -> String {
    let names: Vec<&str> = m.field.iter().map(|f| f.name.as_deref().unwrap_or_default()).collect();
    match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn make_key(
    name: String,
    kind: &'static str,
    default: String,
    values: Vec<String>,
    takes: String,
    notes: Vec<String>,
    r: Rules,
    unit: Option<&'static str>,
    table: &str,
    leaf: String,
    item: bool,
) -> Key {
    Key {
        name,
        kind,
        default,
        values,
        takes,
        notes,
        min: r.min,
        max: r.max,
        finite: r.finite,
        max_len: r.max_len,
        pattern: r.pattern,
        min_items: r.min_items,
        unit,
        table: table.to_string(),
        leaf,
        item,
    }
}

/// A field's buf.validate rules that the reader keeps to.
#[derive(Default)]
struct Rules {
    min: Option<f64>,
    max: Option<f64>,
    finite: bool,
    max_len: Option<u64>,
    pattern: Option<String>,
    min_items: Option<u64>,
}

/// A field's buf.validate rules: a number's (`double`, `uint32`: `gte`, `lte`, `finite`), a duration's `gte`, a
/// string's (`max_len`, `pattern`) and a list's `min_items`. Another is refused here, so it's read first.
fn rules(name: &str, rules: Option<Reflected>) -> Rules {
    let mut out = Rules::default();
    let Some(Reflected::Message(rules)) = rules else { return out };
    for kind in rules.message_descriptor().fields() {
        let r = match (kind.name(), rules.field_by_number(kind.number())) {
            (_, None) => continue,
            ("double" | "uint32" | "string" | "duration" | "repeated", Some(Reflected::Message(r))) => r,
            (other, Some(_)) => panic!("node.toml's {name}: the rule {other} isn't read here"),
        };
        for f in r.message_descriptor().fields() {
            match (kind.name(), f.name(), r.field_by_number(f.number())) {
                (_, _, None) => {}
                ("double", "gte", Some(Reflected::F64(v))) => out.min = Some(*v),
                ("double", "lte", Some(Reflected::F64(v))) => out.max = Some(*v),
                ("double", "finite", Some(Reflected::Bool(v))) => out.finite = *v,
                ("uint32", "gte", Some(Reflected::U32(v))) => out.min = Some(*v as f64),
                ("uint32", "lte", Some(Reflected::U32(v))) => out.max = Some(*v as f64),
                ("duration", "gte", Some(Reflected::Message(d))) => {
                    let secs = match doors::get(d, "seconds") {
                        Some(Reflected::I64(s)) => *s as f64,
                        _ => 0.0,
                    };
                    out.min = Some(secs);
                }
                ("string", "max_len", Some(Reflected::U64(v))) => out.max_len = Some(*v),
                ("string", "pattern", Some(Reflected::String(v))) => out.pattern = Some(v.clone()),
                ("repeated", "min_items", Some(Reflected::U64(v))) => out.min_items = Some(*v),
                (k, other, Some(_)) => panic!("node.toml's {name}: the {k} rule {other} isn't read here"),
            }
        }
    }
    out
}

/// What a key takes, in words, as the file's notes say it.
fn takes(kind: &str, unit: Option<&str>, values: &[String], r: &Rules) -> String {
    let or = |vs: &[String]| match vs.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    };
    match kind {
        "bool" => return "true or false".into(),
        "enum" => return or(values),
        "enums" => return format!("a list of {}", or(values)),
        "duration" => return "a time: 90s, 10m, 1h30m".into(),
        "datetime" => return "a date and time: 2026-11-01T09:00:00Z".into(),
        "handle" => return "a handle: james".into(),
        "string" => {
            return match (&r.pattern, r.max_len) {
                (Some(_), _) => "a time of day: 08:00".into(),
                (None, Some(n)) => format!("words, at most {n} characters"),
                (None, None) => "words".into(),
            }
        }
        _ => {}
    }
    let range = match (r.min, r.max) {
        (Some(lo), Some(hi)) => Some(format!("from {} to {}", number(lo), number(hi))),
        (Some(lo), None) => Some(format!("{} or more", number(lo))),
        (None, Some(hi)) => Some(format!("{} or less", number(hi))),
        (None, None) => None,
    };
    let words: Vec<String> = [unit.map(str::to_string), range].into_iter().flatten().collect();
    if words.is_empty() {
        "a number".into()
    } else {
        words.join(", ")
    }
}

impl Key {
    /// A number it allows: within its limits (a nan is within none).
    fn allows(&self, v: f64) -> bool {
        !v.is_nan()
            && (!self.finite || v.is_finite())
            && self.min.is_none_or(|lo| v >= lo)
            && self.max.is_none_or(|hi| v <= hi)
    }

    /// Its default as the file holds it; None when it has none.
    pub fn default_value(&self) -> Option<toml::Value> {
        if self.default.is_empty() {
            return None;
        }
        Some(match self.kind {
            "bool" => toml::Value::Boolean(self.default == "true"),
            "number" => toml::Value::Float(self.default.parse().ok()?),
            "integer" => toml::Value::Integer(self.default.parse().ok()?),
            _ => toml::Value::String(self.default.clone()),
        })
    }

    /// Whether a value the file has is one it takes, else what's wrong with it.
    fn check(&self, v: &toml::Value) -> Result<(), String> {
        let ok = match (self.kind, v) {
            ("number", toml::Value::Float(g)) => self.allows(*g),
            // a whole number by hand is a number too: `disk_fail_gb = -5`
            ("number", toml::Value::Integer(n)) => self.allows(*n as f64),
            ("integer", toml::Value::Integer(n)) => self.allows(*n as f64),
            ("duration", toml::Value::String(s)) => duration(s).is_some(),
            ("datetime", toml::Value::Datetime(d)) => unix(d).is_some(),
            ("handle", toml::Value::String(s)) => handle(s),
            ("string", toml::Value::String(s)) => {
                self.max_len.is_none_or(|n| s.chars().count() as u64 <= n)
                    && self.pattern.as_deref().is_none_or(|p| regex::Regex::new(p).is_ok_and(|re| re.is_match(s)))
            }
            ("enums", toml::Value::Array(a)) => self.min_items.is_none_or(|n| a.len() as u64 >= n),
            _ => true,
        };
        if ok {
            Ok(())
        } else {
            Err(format!("{} = {}: it takes {}", self.name, shown(v), self.takes))
        }
    }

    /// What was typed, checked, as the file holds it.
    fn parse(&self, value: &str) -> Result<toml::Value, String> {
        let name = &self.name;
        let v = value.trim();
        let wrong = || format!("node.{name} takes {}, not {v:?}", self.takes);
        let out = match self.kind {
            "bool" => match v.to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => toml::Value::Boolean(true),
                "false" | "off" | "no" | "0" => toml::Value::Boolean(false),
                low => return Err(format!("node.{name} takes {}, not {low:?}", self.takes)),
            },
            "number" => {
                let unit = self.unit.map(|u| format!("{u}, ")).unwrap_or_default();
                let range = match (self.min, self.max) {
                    (Some(lo), Some(hi)) => format!(" from {} to {}", number(lo), number(hi)),
                    (Some(lo), None) => format!(" from {} up", number(lo)),
                    (None, Some(hi)) => format!(" up to {}", number(hi)),
                    (None, None) => String::new(),
                };
                return v
                    .parse::<f64>()
                    .ok()
                    .filter(|g| self.allows(*g))
                    .map(toml::Value::Float)
                    .ok_or_else(|| format!("node.{name} takes {unit}a number{range}, not {value:?}"));
            }
            "integer" => toml::Value::Integer(v.parse::<i64>().map_err(|_| wrong())?),
            "enum" => {
                let low = v.to_ascii_lowercase();
                if !self.values.contains(&low) {
                    return Err(wrong());
                }
                toml::Value::String(low)
            }
            "datetime" => toml::Value::Datetime(v.parse::<toml::value::Datetime>().map_err(|_| wrong())?),
            "handle" => toml::Value::String(v.trim_start_matches('@').to_ascii_lowercase()),
            "duration" | "string" => toml::Value::String(v.to_string()),
            // a list on the command line is TOML's own: [{ days = ["mon"], from = "08:00", to = "23:00" }]
            _ => toml::from_str::<toml::Table>(&format!("v = {v}"))
                .ok()
                .and_then(|mut t| t.remove("v"))
                .ok_or_else(wrong)?,
        };
        self.check(&out).map_err(|_| wrong())?;
        Ok(out)
    }
}

/// A handle, as MemberRef's name has it: `james`.
fn handle(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.len() <= 64
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// A time as the file writes one: `90s`, `10m`, `1h30m`, `2h`, `1d`, or `0`.
pub fn duration(s: &str) -> Option<Duration> {
    let s = s.trim();
    if s == "0" {
        return Some(Duration::ZERO);
    }
    let (mut total, mut digits, mut any) = (0u64, String::new(), false);
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            _ => return None,
        };
        let n: u64 = std::mem::take(&mut digits).parse().ok()?;
        total = total.checked_add(n.checked_mul(unit)?)?;
        any = true;
    }
    (any && digits.is_empty()).then_some(Duration::from_secs(total))
}

/// A TOML date and time in unix seconds: with its offset, or with none in this machine's zone. None for a date or
/// a time alone.
pub fn unix(d: &toml::value::Datetime) -> Option<i64> {
    let (date, time) = (d.date?, d.time?);
    let (y, m, day) = (date.year as i64, date.month as i64, date.day as i64);
    let secs = time.hour as i64 * 3600 + time.minute as i64 * 60 + time.second.unwrap_or(0) as i64;
    match d.offset {
        Some(o) => {
            let off = match o {
                toml::value::Offset::Z => 0,
                toml::value::Offset::Custom { minutes } => minutes as i64 * 60,
            };
            Some(days_from_civil(y, m, day) * 86400 + secs - off)
        }
        None => local_epoch(y, m, day, secs),
    }
}

/// Days since 1970-01-01 of a date (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// A wall time in this machine's zone, in unix seconds.
#[cfg(unix)]
fn local_epoch(y: i64, m: i64, d: i64, secs: i64) -> Option<i64> {
    // SAFETY: mktime reads and normalises only the tm it's given
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = (y - 1900) as i32;
    tm.tm_mon = (m - 1) as i32;
    tm.tm_mday = d as i32;
    tm.tm_sec = secs as i32;
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    (t != -1).then_some(t as i64)
}

#[cfg(not(unix))]
fn local_epoch(_y: i64, _m: i64, _d: i64, _secs: i64) -> Option<i64> {
    None
}

/// The key called `name`, but a field of a list's items.
pub fn key(name: &str) -> Option<&'static Key> {
    keys().iter().find(|k| k.name == name && !k.item)
}

/// A value as the file has it: `30`, `"off"`.
fn shown(v: &toml::Value) -> String {
    match v {
        toml::Value::Float(g) => number(*g),
        v => v.to_string(),
    }
}

/// What node.toml says: every key at its default with no file, why when it can't be read or a value is wrong. The
/// old `keep_awake = true` is refused with the words of its new form: the node moves it once, as it starts
/// ([`move_old`]).
pub fn read(file: &Path) -> Result<NodeToml, String> {
    read_bytes(file).1
}

/// [`read`]'s, with the bytes it read (none with no file): node.toml's version is theirs (nodesettings.rs).
pub fn read_bytes(file: &Path) -> (Vec<u8>, Result<NodeToml, String>) {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (vec![], Ok(NodeToml::default())),
        Err(e) => return (vec![], Err(format!("{}: {e}", tilde(file)))),
    };
    let read = match std::str::from_utf8(&bytes) {
        Ok(text) => from_text(text).map_err(|e| format!("{}: {e}", tilde(file))),
        Err(e) => Err(format!("{}: {e}", tilde(file))),
    };
    (bytes, read)
}

fn from_text(text: &str) -> Result<NodeToml, String> {
    from_table(toml::from_str::<toml::Table>(text).map_err(|e| e.message().to_string())?)
}

/// What a table of the file's keys says, checked as the file is when it's read: its keys, their kinds and their
/// limits; why not, in the words reading the file would say.
pub fn from_table(table: toml::Table) -> Result<NodeToml, String> {
    if let Some(toml::Value::Boolean(b)) = table.get("keep_awake") {
        return Err(old_form(*b));
    }
    let t: NodeToml = table.clone().try_into().map_err(|e: toml::de::Error| match e.message() {
        m if m.contains("missing field `awake`") => NO_AWAKE.to_string(),
        m => m.to_string(),
    })?;
    check(&table)?;
    Ok(t)
}

/// A session without `awake`: refused, so a line left out never means "let it sleep".
const NO_AWAKE: &str = "[keep_awake.session] needs `awake = true` (or `awake = false`, to let it sleep): a session \
                        without it isn't read as either";

/// What a bare `keep_awake = true` (or false) is now.
fn old_form(on: bool) -> String {
    let now = if on { "always" } else { "off" };
    format!(
        "keep_awake = {on} is the old form: keep_awake is a table now, `[keep_awake]` with `mode = \"{now}\"` \
         (`pointman config set node.keep_awake.mode {now}`); modes are off, working, always and schedule"
    )
}

/// Every value the file sets, each within its key's limits.
fn check(table: &toml::Table) -> Result<(), String> {
    for k in keys() {
        let Some((list, field)) = k.name.split_once("[].") else {
            if let Some(v) = at(table, &k.name) {
                k.check(v)?;
            }
            continue;
        };
        for item in at(table, list).and_then(toml::Value::as_array).into_iter().flatten() {
            if let Some(v) = item.as_table().and_then(|t| t.get(field)) {
                k.check(v)?;
            }
        }
    }
    Ok(())
}

/// The value at a dotted key of a table: `keep_awake.mode`.
fn at<'a>(table: &'a toml::Table, name: &str) -> Option<&'a toml::Value> {
    let mut parts = name.split('.');
    let mut v = table.get(parts.next()?)?;
    for p in parts {
        v = v.as_table()?.get(p)?;
    }
    Some(v)
}

/// A number as the file has it: `30`, `7.5`.
fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

impl NodeToml {
    /// The keys set, as the file holds them.
    pub fn table(&self) -> toml::Table {
        let mut t = toml::Table::try_from(self).expect("node.toml's values are TOML");
        t.iter_mut().for_each(|(_, v)| datetimes(v));
        t
    }

    /// A key's value as the file holds it, or None at its default.
    pub fn value(&self, name: &str) -> Option<toml::Value> {
        at(&self.table(), name).cloned()
    }

    /// A key's value as the file would have it (`30`, `"off"`), or None at its default.
    pub fn get(&self, name: &str) -> Option<String> {
        self.value(name).map(|v| shown(&v))
    }

    /// A key's value as JSON (a date and time as its text), or None at its default.
    pub fn json(&self, name: &str) -> Option<serde_json::Value> {
        self.value(name).map(|v| json(&v))
    }

    /// Sets a key from what was typed, checked; None puts it back at its default. A table (`keep_awake.session`)
    /// is unset whole.
    pub fn set(&mut self, name: &str, value: Option<&str>) -> Result<(), String> {
        let table = tables().iter().find(|t| t.name == name);
        let k = key(name);
        if k.is_none() && (table.is_none() || value.is_some()) {
            let under: Vec<&str> = keys()
                .iter()
                .filter(|k| !k.item && k.name.starts_with(&format!("{name}.")))
                .map(|k| k.name.as_str())
                .collect();
            return Err(match (name, under.is_empty()) {
                (_, true) => format!("node.{name} isn't one of this machine's settings"),
                ("keep_awake", _) if value.is_some() => {
                    let on = matches!(value.map(str::trim), Some("true" | "on" | "yes" | "1"));
                    format!("node.{}", old_form(on))
                }
                _ => format!("node.{name} is a table: set its keys, node.{}", under.join(", node.")),
            });
        }
        let mut set = self.table();
        let parsed = match (k, value) {
            (Some(k), Some(v)) => Some(k.parse(v)?),
            _ => None,
        };
        put_at(&mut set, name, parsed);
        let checked: Result<NodeToml, toml::de::Error> = set.clone().try_into();
        *self = match checked {
            Ok(t) => t,
            Err(e) if e.message().contains("missing field `awake`") => {
                return Err("node.keep_awake.session needs awake first: `pointman config set \
                            node.keep_awake.session.awake true` (false lets it sleep)"
                    .into())
            }
            Err(e) => return Err(format!("node.{name}: {}", e.message())),
        };
        check(&set).map_err(|e| format!("node.{e}"))?;
        Ok(())
    }
}

/// Sets (Some) or removes (None) the value at a dotted key, making the tables on the way; a table left empty goes.
pub fn put_at(table: &mut toml::Table, name: &str, value: Option<toml::Value>) {
    match name.split_once('.') {
        None => {
            match value {
                Some(v) => table.insert(name.into(), v),
                None => table.remove(name),
            };
        }
        Some((head, rest)) => {
            let sub = table.entry(head).or_insert_with(|| toml::Value::Table(toml::Table::new()));
            if let Some(t) = sub.as_table_mut() {
                put_at(t, rest, value);
                if t.is_empty() {
                    table.remove(head);
                }
            }
        }
    }
}

/// What toml's serializer makes of a date and time outside a TOML document: a table of this one key, its text.
const DATETIME: &str = "$__toml_private_datetime";

/// Each date and time in a value made by serializing (`{ "$__toml_private_datetime" = "…" }`) as one again.
fn datetimes(v: &mut toml::Value) {
    let text = match v {
        toml::Value::Table(t) if t.len() == 1 => t.get(DATETIME).and_then(toml::Value::as_str),
        _ => None,
    };
    if let Some(d) = text.and_then(|s| s.parse::<toml::value::Datetime>().ok()) {
        *v = toml::Value::Datetime(d);
        return;
    }
    match v {
        toml::Value::Table(t) => t.iter_mut().for_each(|(_, v)| datetimes(v)),
        toml::Value::Array(a) => a.iter_mut().for_each(datetimes),
        _ => {}
    }
}

/// A TOML value as JSON: a date and time as its text, a whole number as one (`50`, as the file writes it).
pub fn json(v: &toml::Value) -> serde_json::Value {
    match v {
        toml::Value::String(s) => s.clone().into(),
        toml::Value::Integer(n) => (*n).into(),
        toml::Value::Float(g) if g.fract() == 0.0 && g.abs() < 1e15 => (*g as i64).into(),
        toml::Value::Float(g) => serde_json::Number::from_f64(*g).map(Into::into).unwrap_or_default(),
        toml::Value::Boolean(b) => (*b).into(),
        toml::Value::Datetime(d) => d.to_string().into(),
        toml::Value::Array(a) => a.iter().map(json).collect::<Vec<_>>().into(),
        toml::Value::Table(t) => t.iter().map(|(k, v)| (k.clone(), json(v))).collect::<serde_json::Map<_, _>>().into(),
    }
}

/// Writes node.toml whole: each key with its notes, those at their default commented out, as app.toml is; a
/// table's keys after its `[name]`, its lists' and tables' after its own keys, as TOML has them.
pub fn write(file: &Path, t: &NodeToml) -> Result<(), String> {
    let mut text = String::from(
        "# This machine's node settings: `pointman config set node.<key>` changes one, `unset` puts it back. The\n\
         # node looks at this file every 2 s, and the disk's lines at each reading of it (every minute).\n",
    );
    let set = t.table();
    write_table(&mut text, &set, "");
    replace(file, &text)
}

/// The file written whole to a new file beside it, then renamed over it (through a symlink, to where it points),
/// keeping its permissions: a crash mid-write leaves the old file or the new one, never half of one, which wouldn't
/// read (MB-782: the apps' changes and a session's end write it too, and a file that doesn't read refuses them).
fn replace(file: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let real = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    if let Some(dir) = real.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", tilde(dir)))?;
    }
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = real.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let was = std::fs::metadata(&real).ok().map(|m| m.permissions());
    let wrote = std::fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|_| was.map_or(Ok(()), |p| std::fs::set_permissions(&tmp, p)))
        .and_then(|_| std::fs::rename(&tmp, &real));
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tilde(file)));
    }
    Ok(())
}

/// One table's keys (`table`: "" for the file's own), then its lists, then the tables under it.
fn write_table(text: &mut String, set: &toml::Table, table: &str) {
    let here = |k: &&Key| k.table == table && !k.item;
    for k in keys().iter().filter(here).filter(|k| k.kind != "list") {
        text.push('\n');
        notes(text, &k.notes);
        *text += &format!("#   takes:   {}\n", k.takes);
        if !k.default.is_empty() {
            *text += &format!("#   default: {}\n", k.default);
        }
        *text += &match at(set, &k.name) {
            Some(v) => format!("{} = {}\n", k.leaf, shown(v)),
            None => match k.default_value() {
                Some(d) => format!("# {} = {}\n", k.leaf, shown(&d)),
                None => format!("# {} =\n", k.leaf),
            },
        };
    }
    for k in keys().iter().filter(here).filter(|k| k.kind == "list") {
        text.push('\n');
        notes(text, &k.notes);
        let items = at(set, &k.name).and_then(toml::Value::as_array).cloned().unwrap_or_default();
        if items.is_empty() {
            *text += &format!("#   takes:   {}\n#   default: none\n", k.takes);
        }
        for item in items {
            *text += &format!("[[{}]]\n", k.name);
            let fields = keys().iter().filter(|f| f.item && f.table == k.name);
            for f in fields {
                if let Some(v) = item.as_table().and_then(|t| t.get(&f.leaf)) {
                    *text += &format!("{} = {}\n", f.leaf, shown(v));
                }
            }
        }
    }
    let depth = if table.is_empty() { 0 } else { table.matches('.').count() + 1 };
    for sub in tables().iter().filter(|s| s.name.matches('.').count() == depth && s.name.starts_with(table)) {
        if !table.is_empty() && !sub.name.starts_with(&format!("{table}.")) {
            continue;
        }
        text.push('\n');
        notes(text, &sub.notes);
        // a table that isn't set says so, and its keys stay unwritten until it is (a session's, while none runs)
        let has_default = keys().iter().any(|k| k.table == sub.name && k.default_value().is_some());
        if at(set, &sub.name).is_none() && !has_default {
            *text += &format!("# [{}]\n#   default: none\n", sub.name);
            continue;
        }
        *text += &format!("[{}]\n", sub.name);
        write_table(text, set, &sub.name);
    }
}

fn notes(text: &mut String, notes: &[String]) {
    for n in notes {
        *text += &format!("# {n}\n");
    }
}

/// Sets (or with None, unsets) one key, keeping the rest of the file's. A file that can't be read is written
/// again from its defaults, as the node reads it as if it were.
pub fn put(file: &Path, name: &str, value: Option<&str>) -> Result<NodeToml, String> {
    let mut t = read(file).unwrap_or_default();
    t.set(name, value)?;
    write(file, &t)?;
    Ok(t)
}

/// The old `keep_awake = true` (MB-577) moved to `[keep_awake] mode = "always"`, and `keep_awake = false`
/// dropped (off is the default), once, as the node starts (MB-781). What it did, or None when there was nothing to
/// move. A file that can't be read is left as it is: reading it says why.
pub fn move_old(file: &Path) -> Result<Option<String>, String> {
    let Ok(text) = std::fs::read_to_string(file) else { return Ok(None) };
    let Ok(mut table) = toml::from_str::<toml::Table>(&text) else { return Ok(None) };
    let Some(toml::Value::Boolean(on)) = table.get("keep_awake").cloned() else { return Ok(None) };
    if on {
        let mut ka = toml::Table::new();
        ka.insert("mode".into(), toml::Value::String("always".into()));
        table.insert("keep_awake".into(), toml::Value::Table(ka));
    } else {
        table.remove("keep_awake");
    }
    let t: NodeToml =
        table.clone().try_into().map_err(|e: toml::de::Error| format!("{}: {}", tilde(file), e.message()))?;
    check(&table).map_err(|e| format!("{}: {e}", tilde(file)))?;
    write(file, &t)?;
    Ok(Some(if on {
        format!("{}: keep_awake = true is now [keep_awake] mode = \"always\"", tilde(file))
    } else {
        format!("{}: keep_awake = false is gone (off is the default)", tilde(file))
    }))
}

fn tilde(p: &Path) -> String {
    crate::health::common::tilde(p, &crate::config::home())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-nodetoml-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(FILE)
    }

    fn ka(mode: Mode) -> KeepAwakeToml {
        KeepAwakeToml { mode: Some(mode), ..Default::default() }
    }

    /// Written to a file beside it and renamed over (MB-782): nothing left beside it, its permissions kept, and
    /// through a symlink the file it points at is written, the link left a link.
    #[test]
    fn it_is_written_whole_by_a_rename_keeping_its_mode_and_its_link() {
        let f = scratch("replace");
        let dir = f.parent().unwrap().to_path_buf();
        let t = NodeToml { disk_warn_gb: Some(30.0), ..Default::default() };
        write(&f, &t).unwrap();
        assert_eq!(read(&f).unwrap(), t);
        let names = |d: &Path| {
            let mut n: Vec<String> =
                std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        assert_eq!(names(&dir), [FILE], "nothing left beside it");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
            let t = NodeToml { disk_warn_gb: Some(40.0), keep_awake: ka(Mode::Always), ..Default::default() };
            write(&f, &t).unwrap();
            assert_eq!(read(&f).unwrap(), t);
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600, "its mode kept");

            let elsewhere = scratch("replace-target");
            std::fs::rename(&f, &elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &f).unwrap();
            let t = NodeToml { disk_warn_gb: Some(50.0), ..Default::default() };
            write(&f, &t).unwrap();
            assert!(std::fs::symlink_metadata(&f).unwrap().file_type().is_symlink(), "the link left a link");
            assert_eq!(read(&elsewhere).unwrap(), t, "the file it points at written");
            assert_eq!(names(&dir), [FILE]);
            assert_eq!(names(elsewhere.parent().unwrap()), [FILE]);
        }
    }

    #[test]
    fn each_key_is_set_and_unset_without_losing_the_others() {
        let f = scratch("keys");
        assert_eq!(read(&f), Ok(NodeToml::default()), "no file: every default");
        put(&f, "disk_warn_gb", Some("30")).unwrap();
        put(&f, "keep_awake.mode", Some("Working")).unwrap();
        let t = put(&f, "disk_fail_gb", Some(" 7.5 ")).unwrap();
        let want = NodeToml { keep_awake: ka(Mode::Working), disk_warn_gb: Some(30.0), disk_fail_gb: Some(7.5) };
        assert_eq!(t, want);
        assert_eq!(read(&f), Ok(t));
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("#   default: off\nmode = \"working\"\n"), "{text}");
        assert!(text.contains("#   takes:   GB, 0 or more\n#   default: 50\ndisk_warn_gb = 30\n"), "{text}");
        assert!(text.contains("\ndisk_fail_gb = 7.5\n"), "{text}");
        assert!(text.contains("\n[keep_awake]\n"), "{text}");
        let t = put(&f, "disk_warn_gb", None).unwrap();
        assert_eq!(t, NodeToml { keep_awake: ka(Mode::Working), disk_warn_gb: None, disk_fail_gb: Some(7.5) });
        assert!(std::fs::read_to_string(&f).unwrap().contains("\n# disk_warn_gb = 50\n"));
        // a whole number by hand is a number too
        std::fs::write(&f, "disk_fail_gb = 12\n").unwrap();
        assert_eq!(read(&f).unwrap().disk_fail_gb, Some(12.0));
    }

    #[test]
    fn every_keep_awake_key_is_set_from_the_command_line() {
        let f = scratch("keepawake");
        for (k, v) in [
            ("keep_awake.mode", "schedule"),
            ("keep_awake.linger", "1h30m"),
            ("keep_awake.on_battery", "true"),
            ("keep_awake.stop_below_percent", "35"),
            ("keep_awake.display", "yes"),
            ("keep_awake.windows", r#"[{ days = ["mon", "fri"], from = "22:00", to = "06:00" }]"#),
            ("keep_awake.session.awake", "true"),
            ("keep_awake.session.until", "2026-11-01T09:00:00Z"),
            ("keep_awake.session.by", "@James"),
            ("keep_awake.session.why", "rendering the shorts"),
        ] {
            put(&f, k, Some(v)).unwrap_or_else(|e| panic!("{k} = {v}: {e}"));
        }
        let t = read(&f).unwrap();
        let k = &t.keep_awake;
        assert_eq!((k.mode, k.linger.as_deref(), k.on_battery), (Some(Mode::Schedule), Some("1h30m"), Some(true)));
        assert_eq!((k.stop_below_percent, k.display), (Some(35), Some(true)));
        assert_eq!(
            k.windows,
            [WindowToml { days: vec![Weekday::Mon, Weekday::Fri], from: "22:00".into(), to: "06:00".into() }]
        );
        let s = k.session.clone().unwrap();
        assert_eq!((s.awake, s.by.as_deref(), s.why.as_deref()), (true, Some("james"), Some("rendering the shorts")));
        assert_eq!(s.until.as_ref().and_then(unix), Some(1_793_523_600), "2026-11-01T09:00:00Z");
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(
            text.contains("[[keep_awake.windows]]\ndays = [\"mon\", \"fri\"]\nfrom = \"22:00\"\nto = \"06:00\"\n"),
            "{text}"
        );
        assert!(text.contains("\n[keep_awake.session]\n"), "{text}");
        assert!(text.contains("\nuntil = 2026-11-01T09:00:00Z\n"), "a TOML date and time: {text}");
        assert_eq!(t.json("keep_awake.session.until"), Some(serde_json::json!("2026-11-01T09:00:00Z")));
        assert_eq!(read(&f), Ok(t.clone()), "written as read");
        // the session goes whole, and the rest stays
        let t = put(&f, "keep_awake.session", None).unwrap();
        assert_eq!((t.keep_awake.session, t.keep_awake.mode), (None, Some(Mode::Schedule)));
        assert!(std::fs::read_to_string(&f).unwrap().contains("\n# [keep_awake.session]\n#   default: none\n"));
    }

    #[test]
    fn what_isn_t_a_setting_or_its_kind_is_refused() {
        let f = scratch("wrong");
        assert_eq!(
            put(&f, "disk_warn_gb", Some("lots")),
            Err("node.disk_warn_gb takes GB, a number from 0 up, not \"lots\"".into())
        );
        assert!(put(&f, "disk_fail_gb", Some("-1")).is_err());
        assert!(put(&f, "keep_awake.display", Some("maybe")).unwrap_err().contains("true or false"));
        assert_eq!(
            put(&f, "keep_awake.mode", Some("sometimes")),
            Err("node.keep_awake.mode takes off, working, always or schedule, not \"sometimes\"".into())
        );
        assert!(put(&f, "keep_awake.linger", Some("ten minutes")).unwrap_err().contains("90s, 10m, 1h30m"));
        assert!(put(&f, "keep_awake.stop_below_percent", Some("101")).unwrap_err().contains("from 0 to 100"));
        assert!(put(&f, "keep_awake.session.until", Some("tomorrow")).unwrap_err().contains("date and time"));
        assert!(put(&f, "keep_awake.session.why", Some(&"x".repeat(201))).unwrap_err().contains("200 characters"));
        assert!(put(&f, "keep_awake.windows", Some(r#"[{ days = ["mon"], from = "8am", to = "23:00" }]"#)).is_err());
        assert!(put(&f, "keep_awake.windows", Some(r#"[{ days = [], from = "08:00", to = "23:00" }]"#)).is_err());
        assert!(put(&f, "disk", Some("1")).unwrap_err().contains("isn't one of this machine's settings"));
        assert!(put(&f, "keep_awake", Some("true")).unwrap_err().contains("mode = \"always\""), "the old form's words");
        assert!(put(&f, "keep_awake.session", Some("x")).unwrap_err().contains("is a table: set its keys"));
        assert!(put(&f, "keep_awake.session.until", Some("2026-11-01T09:00:00Z"))
            .unwrap_err()
            .contains("session.awake true"));
        assert!(!f.exists(), "nothing written for a refusal");
        std::fs::write(&f, "disk_warn = 30\n").unwrap();
        assert!(read(&f).unwrap_err().contains("unknown field `disk_warn`"));
        std::fs::write(&f, "disk_warn_gb = \"30\"\n").unwrap();
        assert!(read(&f).unwrap_err().contains("node.toml"));
        // checked when read, as when set
        std::fs::write(&f, "disk_warn_gb = nan\n").unwrap();
        assert!(read(&f).unwrap_err().ends_with("disk_warn_gb = NaN: it takes GB, 0 or more"));
        std::fs::write(&f, "disk_fail_gb = -5\n").unwrap();
        assert!(read(&f).unwrap_err().ends_with("disk_fail_gb = -5: it takes GB, 0 or more"));
        std::fs::write(&f, "[keep_awake]\nmode = \"on\"\n").unwrap();
        assert!(read(&f).unwrap_err().contains("unknown variant `on`"), "{:?}", read(&f));
        std::fs::write(&f, "[keep_awake]\nlinger = \"soon\"\n").unwrap();
        assert!(read(&f).unwrap_err().ends_with("keep_awake.linger = \"soon\": it takes a time: 90s, 10m, 1h30m"));
        std::fs::write(&f, "[[keep_awake.windows]]\ndays = [\"mon\"]\nfrom = \"25:00\"\nto = \"23:00\"\n").unwrap();
        assert!(read(&f).unwrap_err().contains("keep_awake.windows[].from = \"25:00\""), "{:?}", read(&f));
        std::fs::write(&f, "[keep_awake.session]\nuntil = 2026-11-01T09:00:00Z\n").unwrap();
        assert!(read(&f).unwrap_err().ends_with(NO_AWAKE), "{:?}", read(&f));
    }

    /// A bare bool is the old form, refused with the words of the new one; the node moves it once, as it starts.
    #[test]
    fn the_old_bool_is_refused_with_its_new_form() {
        let f = scratch("bool");
        std::fs::write(&f, "keep_awake = true\n").unwrap();
        let e = read(&f).unwrap_err();
        assert!(e.contains("keep_awake = true is the old form") && e.contains("mode = \"always\""), "{e}");
        assert!(e.contains("pointman config set node.keep_awake.mode always"), "{e}");
        std::fs::write(&f, "keep_awake = false\n").unwrap();
        assert!(read(&f).unwrap_err().contains("mode = \"off\""));
    }

    /// node.toml's keys are NodeSettings's (MB-780), and its tables' KeepAwake's, Window's and Session's (MB-781):
    /// the reader takes each field, by its name and kind, and refuses any other key, naming exactly the proto's; its
    /// enums are the proto's values.
    #[test]
    fn the_reader_and_node_settings_agree() {
        fn refused<T: serde::de::DeserializeOwned + std::fmt::Debug>(text: &str) -> Vec<String> {
            let e = toml::from_str::<T>(text).unwrap_err();
            let names: Vec<String> = e
                .message()
                .split("expected")
                .nth(1)
                .unwrap_or("")
                .split('`')
                .skip(1)
                .step_by(2)
                .map(String::from)
                .collect();
            assert!(!names.is_empty(), "{}", e.message());
            names
        }
        let fields = |table: &str| -> Vec<String> {
            keys()
                .iter()
                .filter(|k| k.table == table)
                .map(|k| k.leaf.clone())
                .chain(
                    tables().iter().filter_map(|t| {
                        t.name.rsplit_once('.').filter(|(p, _)| *p == table).map(|(_, l)| l.to_string())
                    }),
                )
                .chain(tables().iter().filter(|t| !t.name.contains('.') && table.is_empty()).map(|t| t.name.clone()))
                .collect()
        };
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        assert_eq!(sorted(refused::<NodeToml>("not_a_key = 1\n")), sorted(fields("")), "NodeToml is NodeSettings");
        assert_eq!(sorted(refused::<KeepAwakeToml>("not_a_key = 1\n")), sorted(fields("keep_awake")), "KeepAwake");
        let window = "days = [\"mon\"]\nfrom = \"08:00\"\nto = \"09:00\"\nnot_a_key = 1\n";
        assert_eq!(sorted(refused::<WindowToml>(window)), sorted(fields("keep_awake.windows")), "Window");
        let session = "awake = true\nnot_a_key = 1\n";
        assert_eq!(sorted(refused::<SessionToml>(session)), sorted(fields("keep_awake.session")), "Session");
        let mode = key("keep_awake.mode").unwrap();
        assert_eq!(refused::<KeepAwakeToml>("mode = \"x\"\n"), mode.values, "Mode's values");
        let days = keys().iter().find(|k| k.name == "keep_awake.windows[].days").unwrap();
        assert_eq!(refused::<WindowToml>("days = [\"x\"]\nfrom = \"\"\nto = \"\"\n"), days.values, "Weekday's");
        for k in keys().iter().filter(|k| !k.item) {
            assert!(!k.notes.is_empty(), "{}: its comment", k.name);
            let Some(d) = k.default_value() else { continue };
            let mut t = NodeToml::default();
            let typed = match &d {
                toml::Value::String(s) => s.clone(),
                v => shown(v),
            };
            t.set(&k.name, Some(&typed)).unwrap_or_else(|e| panic!("{}: its default is refused: {e}", k.name));
            assert_eq!(t.value(&k.name), Some(d), "{}: NodeToml holds it", k.name);
        }
        for t in tables() {
            assert!(!t.notes.is_empty(), "[{}]: its comment", t.name);
        }
    }

    /// Window's `from` and `to` are checked by their buf.validate patterns, as core's protovalidate will check them.
    #[test]
    fn a_window_s_times_are_its_patterns() {
        let from = keys().iter().find(|k| k.name == "keep_awake.windows[].from").unwrap();
        let to = keys().iter().find(|k| k.name == "keep_awake.windows[].to").unwrap();
        for (v, f, t) in [("08:00", true, true), ("23:59", true, true), ("24:00", false, true), ("8:00", false, false)]
        {
            let s = toml::Value::String(v.into());
            assert_eq!((from.check(&s).is_ok(), to.check(&s).is_ok()), (f, t), "{v}");
        }
    }

    /// node.toml as the node wrote it before its keys were NodeSettings's (origin/main's hand-written KEYS, MB-780).
    const BEFORE: &str = r#"# This machine's node settings: `pointman config set node.<key>` changes one, `unset` puts it back. The
# node looks at this file every 2 s, and the disk's lines at each reading of it (every minute).

# Keep this Mac from sleeping while it's idle, as `caffeinate -i` does, for as long as the node runs, so
# its jobs don't wait for it to wake. The display still sleeps; closing the lid still does. Only a Mac.
#   takes:   true or false
#   default: false
keep_awake = true

# Under this much room left on home's disk, a Needs you card for this machine's person, which names
# the folders that grew most (node health's `disk`). It clears 2 GB over it.
#   takes:   GB, 0 or more
#   default: 50
# disk_warn_gb = 50

# Under this much room left on home's disk, node health's `disk` part fails.
#   takes:   GB, 0 or more
#   default: 20
# disk_fail_gb = 20
"#;

    /// The same, after the node moved it (MB-781): written by this code, byte for byte.
    const AFTER: &str = r#"# This machine's node settings: `pointman config set node.<key>` changes one, `unset` puts it back. The
# node looks at this file every 2 s, and the disk's lines at each reading of it (every minute).

# Under this much room left on home's disk, a Needs you card for this machine's person, which names
# the folders that grew most (node health's `disk`). It clears 2 GB over it.
#   takes:   GB, 0 or more
#   default: 50
# disk_warn_gb = 50

# Under this much room left on home's disk, node health's `disk` part fails.
#   takes:   GB, 0 or more
#   default: 20
# disk_fail_gb = 20

# Whether, and when, the node keeps this machine from sleeping while it's idle. Node health's
# `node/awake` says what it does now, and why.
[keep_awake]

# When to keep this machine awake: off (the system decides), working (while an agent run, an extension
# job or a call goes here, and `linger` after; a terminal counts for `linger` after its last input or
# output), always (while the node runs), or schedule (within `windows`).
#   takes:   off, working, always or schedule
#   default: off
mode = "always"

# How long working mode keeps it awake after the last work here ends.
#   takes:   a time: 90s, 10m, 1h30m
#   default: 10m
# linger = "10m"

# Let the mode keep it awake on battery too (a session does anyway). Even then it stops below
# `stop_below_percent` and in Low Power Mode.
#   takes:   true or false
#   default: false
# on_battery = false

# On battery, stop under this much charge left (a session started under it carries on).
#   takes:   percent, from 0 to 100
#   default: 20
# stop_below_percent = 20

# Keep the display awake too, not only the machine.
#   takes:   true or false
#   default: false
# display = false

# When schedule mode keeps it awake, each `[[keep_awake.windows]]` a window in this machine's own time:
# `days = ["mon", "tue"]`, `from = "08:00"`, `to = "23:00"` (one that ends before it starts goes on
# past midnight).
#   takes:   keep_awake.windows tables, each with days, from and to
#   default: none

# For a while, whatever the mode says: `[keep_awake.session]`. The node removes it when it ends.
# [keep_awake.session]
#   default: none
"#;

    /// The Air's node.toml as it is on 1 Nov 2026 (airlane, 28894 [30432]: 856 bytes), moved once at the node's
    /// first start, then left alone.
    #[test]
    fn the_air_s_node_toml_moves_to_always_once() {
        assert_eq!(BEFORE.len(), 856, "the Air's file, as airlane pasted it");
        let f = scratch("before");
        std::fs::write(&f, BEFORE).unwrap();
        assert!(read(&f).unwrap_err().contains("the old form"), "refused until it's moved");
        let said = move_old(&f).unwrap().unwrap();
        assert!(said.ends_with("keep_awake = true is now [keep_awake] mode = \"always\""), "{said}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), AFTER, "written whole, byte for byte");
        assert_eq!(read(&f), Ok(NodeToml { keep_awake: ka(Mode::Always), ..Default::default() }));
        assert_eq!(move_old(&f), Ok(None), "once: nothing to move after");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), AFTER);
        // off was the default: the line goes, the rest stays
        std::fs::write(&f, BEFORE.replace("keep_awake = true", "keep_awake = false")).unwrap();
        assert!(move_old(&f).unwrap().unwrap().ends_with("keep_awake = false is gone (off is the default)"));
        assert_eq!(read(&f), Ok(NodeToml::default()));
        // nothing there, or a file that isn't TOML: nothing moved, nothing written
        let g = scratch("none");
        assert_eq!(move_old(&g), Ok(None));
        assert!(!g.exists());
        std::fs::write(&g, "keep_awake = \n").unwrap();
        assert_eq!(move_old(&g), Ok(None));
        assert_eq!(std::fs::read_to_string(&g).unwrap(), "keep_awake = \n");
    }

    #[test]
    fn a_time_is_written_as_people_do() {
        for (s, secs) in [("90s", 90), ("10m", 600), ("1h30m", 5400), ("2h", 7200), ("1d", 86400), ("0", 0)] {
            assert_eq!(duration(s), Some(Duration::from_secs(secs)), "{s}");
        }
        for s in ["", "10", "m", "1.5h", "-1m", "10 m", "ten"] {
            assert_eq!(duration(s), None, "{s}");
        }
        let at = |s: &str| unix(&s.parse::<toml::value::Datetime>().unwrap());
        assert_eq!(at("2026-11-01T09:00:00Z"), Some(1_793_523_600));
        assert_eq!(at("2026-11-01T10:00:00+01:00"), Some(1_793_523_600));
        assert_eq!(at("2026-11-01"), None, "a date alone");
        assert_eq!(at("09:00:00"), None, "a time alone");
        assert!(at("2026-11-01T09:00:00").is_some(), "this machine's own time");
    }

    #[test]
    fn the_keys_take_what_the_proto_says() {
        let takes: Vec<(&str, &str)> = keys().iter().map(|k| (k.name.as_str(), k.takes.as_str())).collect();
        assert_eq!(
            takes,
            [
                ("disk_warn_gb", "GB, 0 or more"),
                ("disk_fail_gb", "GB, 0 or more"),
                ("keep_awake.mode", "off, working, always or schedule"),
                ("keep_awake.linger", "a time: 90s, 10m, 1h30m"),
                ("keep_awake.windows", "keep_awake.windows tables, each with days, from and to"),
                ("keep_awake.windows[].days", "a list of mon, tue, wed, thu, fri, sat or sun"),
                ("keep_awake.windows[].from", "a time of day: 08:00"),
                ("keep_awake.windows[].to", "a time of day: 08:00"),
                ("keep_awake.on_battery", "true or false"),
                ("keep_awake.stop_below_percent", "percent, from 0 to 100"),
                ("keep_awake.display", "true or false"),
                ("keep_awake.session.awake", "true or false"),
                ("keep_awake.session.until", "a date and time: 2026-11-01T09:00:00Z"),
                ("keep_awake.session.by", "a handle: james"),
                ("keep_awake.session.why", "words, at most 200 characters"),
            ]
        );
    }
}
