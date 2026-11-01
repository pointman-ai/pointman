//! node.toml as NodeSettings (MB-782, docs/dev/keep-awake.md): what the node says of its machine's own settings to
//! core, and the job that changes them from the apps.
//!
//! - **Both ways by NodeSettings' descriptor,** as nodetoml.rs reads and writes the file: a field's name is its key, a
//!   message its table, a list of messages a list of tables. An enum is its word (MODE_ALWAYS is `always`,
//!   WEEKDAY_MON `mon`), a Duration a time as the file writes one (`10m`), a Timestamp a TOML date and time, and a
//!   MemberRef its handle (`by = "james"`).
//! - **Its version** ([`version`]): the first 16 hex characters of the SHA-256 of the file's bytes; no file is no
//!   bytes.
//! - **`node.settings.update`** ([`update`]): the fields its `update_mask` names, if the file is still at the
//!   `version` given, checked as the file is when it's read, and written whole as nodetoml writes it.
//! - **The report** ([`Reporter`]): NodeOffer's settings, settings_version and awake, in the hello and in an update
//!   whenever the file's version changes (a hand edit too: the keeper looks every 2 s) or what keeping the machine
//!   awake comes to does; at most one every 2 s.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use buffa::editions::FieldPresence;
use buffa::MessageName;
use buffa_descriptor::{EnumDescriptor, FieldDescriptor, FieldKind, MessageDescriptor, ScalarType, SingularKind};
use buffa_types::google::protobuf::{Duration, Timestamp};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::awake::Keeper;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::nodetoml::{self, NodeToml};
use crate::proto::{Command, SettingsReport};
use crate::stream::Stream;
use crate::types::pointman::v1::{KeepAwakeStatus, NodeSettings, NodeSettingsUpdateParams, NodeSettingsUpdateResult};
use crate::types::pool;

/// The job that changes node.toml.
pub const KIND: &str = "node.settings.update";
/// Why an update made from an older copy of the file is refused.
pub const CHANGED: &str = "node.toml changed since it was read";
/// Why an update of a file that doesn't read is refused: written over, what the person typed would be lost unseen.
pub const UNREAD: &str = "node.toml doesn't read, so nothing was changed";
/// How often an update of the report goes to core, at most.
pub const EVERY: std::time::Duration = crate::awake::EVERY;
/// How far `awake.until` moves before it's news.
const UNTIL_MOVES: i64 = 60;

const DURATION: &str = "google.protobuf.Duration";
const TIMESTAMP: &str = "google.protobuf.Timestamp";
const MEMBER_REF: &str = "pointman.v1.MemberRef";
/// The messages a key holds as one value: a time, a date and time, a handle. Never tables.
const ONE_VALUE: [&str; 3] = [DURATION, TIMESTAMP, MEMBER_REF];

pub fn is_settings_kind(kind: &str) -> bool {
    kind == KIND
}

/// node.toml's version: the first 16 hex characters of the SHA-256 of its bytes (none with no file).
pub fn version(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn descriptor() -> &'static MessageDescriptor {
    pool().message_by_name(NodeSettings::FULL_NAME).expect("NodeSettings is in the built-in descriptors")
}

// ---------------------------------------------------------------- the file as NodeSettings

/// What node.toml says, as NodeSettings: each key it sets, the rest unset (at its default).
pub fn settings(t: &NodeToml) -> NodeSettings {
    let json = table_json(descriptor(), &t.table());
    // nodetoml's reader took each value, and a test holds its kinds to NodeSettings', so this never fails
    serde_json::from_value(json).unwrap_or_else(|e| {
        warn!("node.toml as NodeSettings: {e}");
        NodeSettings::default()
    })
}

/// A table of the file as message `m`'s standard JSON.
fn table_json(m: &MessageDescriptor, t: &toml::Table) -> Value {
    let mut out = Map::new();
    for f in m.fields() {
        let Some(v) = t.get(f.name()) else { continue };
        let got = match f.kind() {
            FieldKind::List(kind) => {
                v.as_array().map(|items| Value::Array(items.iter().filter_map(|x| value_json(kind, x)).collect()))
            }
            FieldKind::Singular(kind) => value_json(kind, v),
            FieldKind::Map { .. } => None,
        };
        if let Some(got) = got {
            out.insert(f.json_name().to_string(), got);
        }
    }
    Value::Object(out)
}

fn value_json(kind: SingularKind, v: &toml::Value) -> Option<Value> {
    Some(match kind {
        SingularKind::Message(idx) => {
            let m = pool().message(idx);
            match m.full_name() {
                DURATION => {
                    let d = nodetoml::duration(v.as_str()?)?;
                    serde_json::to_value(Duration { seconds: d.as_secs() as i64, ..Default::default() }).ok()?
                }
                TIMESTAMP => {
                    let seconds = nodetoml::unix(v.as_datetime()?)?;
                    serde_json::to_value(Timestamp { seconds, ..Default::default() }).ok()?
                }
                MEMBER_REF => json!({"name": v.as_str()?}),
                _ => table_json(m, v.as_table()?),
            }
        }
        SingularKind::Enum(idx) => {
            let e = pool().enumeration(idx);
            let name = format!("{}{}", prefix(e), v.as_str()?.to_uppercase());
            e.value_by_name(&name)?;
            Value::String(name)
        }
        SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => {
            let x = v.as_float().or_else(|| v.as_integer().map(|n| n as f64))?;
            Value::Number(serde_json::Number::from_f64(x)?)
        }
        SingularKind::Scalar(ScalarType::Bool) => Value::Bool(v.as_bool()?),
        SingularKind::Scalar(ScalarType::String) => Value::String(v.as_str()?.to_string()),
        SingularKind::Scalar(_) => json!(v.as_integer()?),
    })
}

/// An enum's values' prefix: `MODE_` for MODE_UNSPECIFIED's.
fn prefix(e: &EnumDescriptor) -> String {
    let first = e.values().first().map(|v| v.name()).unwrap_or_default();
    first.strip_suffix("UNSPECIFIED").unwrap_or(first).to_string()
}

// ---------------------------------------------------------------- NodeSettings as the file

/// A field's value in the standard JSON as the file holds it, at `path` (`keep_awake.mode`); None leaves it out. One
/// that isn't of the field's kind is refused, naming it; one of its kind but outside its limits is the file check's
/// to refuse (nodetoml::from_table), in the words reading the file would say.
fn field_toml(path: &str, f: &FieldDescriptor, v: Option<&Value>) -> Result<Option<toml::Value>, String> {
    let v = v.filter(|v| !v.is_null());
    match (f.kind(), v) {
        (FieldKind::List(kind), v) => {
            let items = match v {
                None => &[][..],
                Some(Value::Array(items)) => items.as_slice(),
                Some(v) => return Err(format!("{path}: {v} isn't a list")),
            };
            let mut out = vec![];
            for (i, x) in items.iter().enumerate() {
                out.extend(value_toml(&format!("{path}[{i}]"), kind, x)?);
            }
            Ok(Some(toml::Value::Array(out)))
        }
        (FieldKind::Singular(kind), Some(v)) => value_toml(path, kind, v),
        // a field with no presence is its zero when the JSON leaves it out, written: a session's `awake = false`
        (FieldKind::Singular(SingularKind::Scalar(t)), None) if f.presence() == FieldPresence::Implicit => {
            Ok(Some(zero(t)))
        }
        _ => Ok(None),
    }
}

fn zero(t: ScalarType) -> toml::Value {
    match t {
        ScalarType::Bool => toml::Value::Boolean(false),
        ScalarType::String | ScalarType::Bytes => toml::Value::String(String::new()),
        ScalarType::Double | ScalarType::Float => toml::Value::Float(0.0),
        _ => toml::Value::Integer(0),
    }
}

fn value_toml(path: &str, kind: SingularKind, v: &Value) -> Result<Option<toml::Value>, String> {
    let wrong = |what: &str| Err(format!("{path}: {v} isn't {what}"));
    Ok(Some(match kind {
        SingularKind::Message(idx) => {
            let m = pool().message(idx);
            match m.full_name() {
                DURATION => match serde_json::from_value::<Duration>(v.clone()) {
                    Ok(d) => toml::Value::String(time_text(d.seconds, d.nanos)),
                    Err(_) => return wrong("a time"),
                },
                // RFC 3339, as the standard JSON writes it, is a TOML date and time
                TIMESTAMP => match serde_json::from_value::<Timestamp>(v.clone())
                    .ok()
                    .and_then(|t| serde_json::to_value(t).ok())
                    .and_then(|t| t.as_str()?.parse::<toml::value::Datetime>().ok())
                {
                    Some(d) => toml::Value::Datetime(d),
                    None => return wrong("a date and time"),
                },
                MEMBER_REF => match v.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
                    Some(name) => toml::Value::String(name.trim_start_matches('@').to_string()),
                    None => return wrong("a handle (a MemberRef's name)"),
                },
                _ => match v.as_object() {
                    Some(o) => toml::Value::Table(message_toml(path, m, o)?),
                    None => return wrong("a table"),
                },
            }
        }
        SingularKind::Enum(idx) => {
            let e = pool().enumeration(idx);
            let value = match v {
                Value::String(s) => e.value_by_name(s),
                Value::Number(n) => n.as_i64().and_then(|n| i32::try_from(n).ok()).and_then(|n| e.value(n)),
                _ => None,
            };
            let p = prefix(e);
            let word = |name: &str| name.strip_prefix(&p).unwrap_or(name).to_lowercase();
            let Some(value) = value else {
                let words: Vec<String> = e.values().iter().skip(1).map(|x| word(x.name())).collect();
                return wrong(&format!("one of {}", words.join(", ")));
            };
            if value.number() == 0 {
                return Ok(None); // unspecified: unset, at its default
            }
            toml::Value::String(word(value.name()))
        }
        SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => match v {
            Value::Number(n) => toml::Value::Float(n.as_f64().unwrap_or_default()),
            // the standard JSON's words for what isn't a number (the file's check refuses them)
            Value::String(s) if s == "NaN" => toml::Value::Float(f64::NAN),
            Value::String(s) if s == "Infinity" => toml::Value::Float(f64::INFINITY),
            Value::String(s) if s == "-Infinity" => toml::Value::Float(f64::NEG_INFINITY),
            _ => return wrong("a number"),
        },
        SingularKind::Scalar(ScalarType::Bool) => match v.as_bool() {
            Some(b) => toml::Value::Boolean(b),
            None => return wrong("true or false"),
        },
        SingularKind::Scalar(ScalarType::String) => match v.as_str() {
            Some(s) => toml::Value::String(s.to_string()),
            None => return wrong("text"),
        },
        SingularKind::Scalar(_) => match v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())) {
            Some(n) => toml::Value::Integer(n),
            None => return wrong("a whole number"),
        },
    }))
}

/// Message `m`'s standard JSON as a table of the file: each field it sets, and each with no presence (its zero when
/// left out).
fn message_toml(path: &str, m: &MessageDescriptor, o: &Map<String, Value>) -> Result<toml::Table, String> {
    let mut out = toml::Table::new();
    for f in m.fields() {
        let v = o.get(f.json_name()).or_else(|| o.get(f.name()));
        let at = if path.is_empty() { f.name().to_string() } else { format!("{path}.{}", f.name()) };
        if let Some(t) = field_toml(&at, f, v)? {
            out.insert(f.name().to_string(), t);
        }
    }
    Ok(out)
}

/// A Duration as the file writes a time: `90s` is `1m30s`, `10m`, `1h30m`, `1d`, `0`. One it can't hold (under none,
/// or with part of a second) is written as it is, for the file's check to refuse.
fn time_text(seconds: i64, nanos: i32) -> String {
    if nanos != 0 || seconds < 0 {
        return format!("{}s", seconds as f64 + f64::from(nanos) / 1e9);
    }
    if seconds == 0 {
        return "0".into();
    }
    let (mut left, mut out) = (seconds, String::new());
    for (unit, n) in [("d", 86_400), ("h", 3600), ("m", 60), ("s", 1)] {
        if left >= n {
            out += &format!("{}{unit}", left / n);
            left %= n;
        }
    }
    out
}

/// NodeSettings whole as the file's keys: what writing it would set (the tests' way back; the job's is [`masked`]).
#[cfg(test)]
pub fn table(s: &NodeSettings) -> Result<toml::Table, String> {
    let json = serde_json::to_value(s).map_err(|e| format!("settings: {e}"))?;
    message_toml("", descriptor(), json.as_object().unwrap_or(&Map::new()))
}

// ---------------------------------------------------------------- update_mask

/// The fields a path of NodeSettings' names, from the top: `keep_awake.mode` is KeepAwake's `mode`, in NodeSettings'
/// `keep_awake`. A path through a list or a value (a time, a handle) isn't one, nor a name it hasn't got.
fn fields(path: &str) -> Result<Vec<&'static FieldDescriptor>, String> {
    let bad = || format!("update_mask: {path:?} isn't one of node.toml's settings (NodeSettings' fields)");
    let mut m = descriptor();
    let mut out: Vec<&'static FieldDescriptor> = vec![];
    for name in path.split('.') {
        if let Some(last) = out.last() {
            m = match last.kind() {
                FieldKind::Singular(SingularKind::Message(idx))
                    if !ONE_VALUE.contains(&pool().message(idx).full_name()) =>
                {
                    pool().message(idx)
                }
                _ => return Err(bad()),
            };
        }
        out.push(m.field_by_name(name).ok_or_else(bad)?);
    }
    Ok(out)
}

/// The file's keys, with the fields `mask` names taken from `new`: each set, a message's replaced whole, and one `new`
/// leaves unset taken off the file. Every path is checked before any is taken.
pub fn masked(keys: &mut toml::Table, new: &NodeSettings, mask: &[String]) -> Result<(), String> {
    if mask.is_empty() {
        return Err("update_mask names nothing to change".into());
    }
    let chains = mask.iter().map(|p| fields(p).map(|c| (p, c))).collect::<Result<Vec<_>, _>>()?;
    let new = serde_json::to_value(new).map_err(|e| format!("settings: {e}"))?;
    for (path, chain) in chains {
        let at = chain.iter().try_fold(&new, |v, f| v.get(f.json_name()).or_else(|| v.get(f.name())));
        let f = chain.last().expect("a path has a field");
        nodetoml::put_at(keys, path, field_toml(path, f, at)?);
    }
    Ok(())
}

// ---------------------------------------------------------------- the job

/// node.toml's job: the file, and the keeper that follows it.
pub struct Settings {
    file: PathBuf,
    keeper: Arc<Keeper>,
}

impl Settings {
    pub fn new(file: PathBuf, keeper: Arc<Keeper>) -> Arc<Settings> {
        Arc::new(Settings { file, keeper })
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let p: NodeSettingsUpdateParams = match jobparams::params(&cmd.params) {
            Ok(p) => p,
            Err(e) => return refused(e),
        };
        let (file, keeper) = (self.file.clone(), self.keeper.clone());
        tokio::task::spawn_blocking(move || update(&file, &keeper, &p))
            .await
            .unwrap_or_else(|_| refused(format!("{KIND} crashed on this node")))
    }
}

fn refused(message: String) -> Outcome {
    Outcome { status: "failed", message, result: None }
}

/// The file as its result says it: its settings (none when it can't be read), its version, and what keeping the
/// machine awake comes to.
fn answer(read: &Result<NodeToml, String>, bytes: &[u8], awake: KeepAwakeStatus, conflict: bool) -> Value {
    jobparams::value(&NodeSettingsUpdateResult {
        settings: read.as_ref().ok().map(settings).into(),
        version: version(bytes),
        awake: awake.into(),
        conflict,
        ..Default::default()
    })
}

/// `node.settings.update`: the fields `update_mask` names from `settings`, if the file is still at `version` (none:
/// over whatever it holds). Checked as reading the file checks it, and written whole, its notes with it; then the
/// keeper looks at once, and the answer is the file and what it does after that look. A file that doesn't read is
/// refused, left as it is ([`UNREAD`]): this job is sent from away from the machine, so unlike `pointman config set`
/// (nodetoml::put) nobody would see what writing it again from its defaults took out. No file is its defaults.
pub fn update(file: &Path, keeper: &Keeper, p: &NodeSettingsUpdateParams) -> Outcome {
    // between the keeper's looks: one that ends a session rewrites the file, and would write over this change
    if let Err(out) = keeper.between_looks(|| change(file, keeper, p)) {
        return out;
    }
    let changed = format!("node.toml: {} changed", p.update_mask.join(", "));
    info!("{changed}");
    keeper.look_now();
    let (bytes, read) = nodetoml::read_bytes(file);
    Outcome { status: "done", message: changed, result: Some(answer(&read, &bytes, keeper.status(), false)) }
}

/// The file read, its version checked, the file refused if it doesn't read, the mask taken, checked, and written; or
/// why not, as the job ends.
fn change(file: &Path, keeper: &Keeper, p: &NodeSettingsUpdateParams) -> Result<(), Outcome> {
    let (bytes, read) = nodetoml::read_bytes(file);
    if p.version.as_deref().is_some_and(|v| v != version(&bytes)) {
        let result = answer(&read, &bytes, keeper.status(), true);
        return Err(Outcome { status: "failed", message: CHANGED.into(), result: Some(result) });
    }
    let mut keys = match &read {
        Ok(t) => t.table(),
        Err(why) => {
            let result = answer(&read, &bytes, keeper.status(), false);
            return Err(Outcome { status: "failed", message: format!("{UNREAD}: {why}"), result: Some(result) });
        }
    };
    let none = NodeSettings::default();
    masked(&mut keys, p.settings.as_option().unwrap_or(&none), &p.update_mask).map_err(refused)?;
    let t = nodetoml::from_table(keys).map_err(refused)?;
    nodetoml::write(file, &t).map_err(refused)
}

// ---------------------------------------------------------------- the report

/// What the node said last of its settings, and when: core hears again once it changes, at most every [`EVERY`].
pub struct Reporter {
    stream: Arc<Stream>,
    sent: Mutex<Option<(SettingsReport, Instant)>>,
}

impl Reporter {
    pub fn new(stream: Arc<Stream>) -> Arc<Reporter> {
        Arc::new(Reporter { stream, sent: Mutex::default() })
    }

    /// After each of the keeper's looks: what it says now goes to core when it's news (the first look's for the
    /// hello). Whether it went.
    pub fn tick(&self, keeper: &Keeper) -> bool {
        self.tick_at(keeper.report(), Instant::now())
    }

    fn tick_at(&self, now: SettingsReport, at: Instant) -> bool {
        let mut sent = self.sent.lock().unwrap();
        match &*sent {
            Some((was, _)) if !news(was, &now) => return false,
            // the keeper's next look sends it
            Some((_, when)) if at.saturating_duration_since(*when) < EVERY => return false,
            _ => {}
        }
        *sent = Some((now.clone(), at));
        // under the lock, so two looks' reports never cross
        self.stream.report(now);
        true
    }
}

/// Whether core should hear `now`, having heard `was`: the file's version, its settings, or what keeping the machine
/// awake comes to changed; its `until` only once it's moved a minute or more.
pub fn news(was: &SettingsReport, now: &SettingsReport) -> bool {
    let (a, b) = (was.awake.clone().unwrap_or_default(), now.awake.clone().unwrap_or_default());
    let until = match (a.until.as_option(), b.until.as_option()) {
        (Some(x), Some(y)) => (x.seconds - y.seconds).abs() >= UNTIL_MOVES,
        (x, y) => x.is_some() != y.is_some(),
    };
    was.version != now.version
        || was.settings != now.settings
        || was.awake.is_some() != now.awake.is_some()
        || until
        || a.holding != b.holding
        || a.mode != b.mode
        || a.why != b.why
        || a.blocked != b.blocked
        || a.hint != b.hint
        || a.assertions != b.assertions
        || a.others != b.others
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration as Wait;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-nodesettings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(nodetoml::FILE)
    }

    /// Every key node.toml has, two windows and a session that lets the machine sleep, as a person writes them. The
    /// session ends long after any run of these tests, so the keeper never takes it out.
    const EVERY_KEY: &str = r#"disk_warn_gb = 30
disk_fail_gb = 7.5

[keep_awake]
mode = "schedule"
linger = "1h30m"
on_battery = true
stop_below_percent = 35
display = true

[[keep_awake.windows]]
days = ["mon", "fri"]
from = "22:00"
to = "06:00"

[[keep_awake.windows]]
days = ["sat"]
from = "08:00"
to = "24:00"

[keep_awake.session]
awake = false
until = 2099-11-01T09:00:00Z
by = "james"
why = "rendering the shorts"
"#;

    /// `text` as node.toml reads it, in a folder of its own (tests run side by side).
    fn read(text: &str) -> NodeToml {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let f = scratch(&format!("read{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::write(&f, text).unwrap();
        nodetoml::read(&f).unwrap()
    }

    /// node.toml as NodeSettings and back, over the file's real shapes: each key's kind as the proto has it, and back
    /// the same file.
    #[test]
    fn node_toml_is_node_settings_both_ways() {
        let t = read(EVERY_KEY);
        let s = settings(&t);
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            json!({
                "diskWarnGb": 30.0,
                "diskFailGb": 7.5,
                "keepAwake": {
                    "mode": "MODE_SCHEDULE",
                    "linger": "5400s",
                    "windows": [
                        {"days": ["WEEKDAY_MON", "WEEKDAY_FRI"], "from": "22:00", "to": "06:00"},
                        {"days": ["WEEKDAY_SAT"], "from": "08:00", "to": "24:00"}
                    ],
                    "onBattery": true,
                    "stopBelowPercent": 35,
                    "display": true,
                    // awake = false is proto3's zero, so the JSON leaves it out
                    "session": {"until": "2099-11-01T09:00:00Z", "by": {"name": "james"}, "why": "rendering the shorts"}
                }
            })
        );
        let back = nodetoml::from_table(table(&s).unwrap()).unwrap();
        assert_eq!(back, t, "back, the same keys");
        assert_eq!(
            back.keep_awake.session.as_ref().map(|x| x.awake),
            Some(false),
            "a session's awake = false, written"
        );
        // linger as people write it, from the Duration
        let s = settings(&read("[keep_awake]\nlinger = \"90s\"\n"));
        let back = nodetoml::from_table(table(&s).unwrap()).unwrap();
        assert_eq!(back.keep_awake.linger.as_deref(), Some("1m30s"));
        // the Air's file, once moved (MB-781); and no file at all
        let s = settings(&read("[keep_awake]\nmode = \"always\"\n"));
        assert_eq!(serde_json::to_value(&s).unwrap(), json!({"keepAwake": {"mode": "MODE_ALWAYS"}}));
        assert_eq!(settings(&NodeToml::default()), NodeSettings::default());
        assert_eq!(table(&NodeSettings::default()).unwrap(), toml::Table::new());
        // a date and time with no zone is this machine's: the same moment, with its zone
        let local = read("[keep_awake.session]\nawake = true\nuntil = 2026-11-01T09:00:00\n");
        let back = nodetoml::from_table(table(&settings(&local)).unwrap()).unwrap();
        let until =
            |t: &NodeToml| t.keep_awake.session.as_ref().and_then(|s| s.until.as_ref()).and_then(nodetoml::unix);
        assert_eq!(until(&back), until(&local));
        assert!(until(&local).is_some());
    }

    #[test]
    fn a_time_is_written_as_the_file_writes_one() {
        for (secs, text) in [(0, "0"), (90, "1m30s"), (600, "10m"), (900, "15m"), (5400, "1h30m"), (86_400, "1d")] {
            assert_eq!(time_text(secs, 0), text);
            assert_eq!(nodetoml::duration(text), Some(Wait::from_secs(secs as u64)), "{text}");
        }
        // what the file can't hold, as it is, for its check to refuse
        assert_eq!(nodetoml::duration(&time_text(-5, 0)), None);
        assert_eq!(nodetoml::duration(&time_text(1, 500_000_000)), None);
    }

    /// The version is the bytes': the same bytes, the same version; a byte changed, another. No file is no bytes.
    #[test]
    fn the_version_is_the_file_s_bytes() {
        assert_eq!(version(b""), "e3b0c44298fc1c14", "SHA-256 of nothing, its first 16 hex characters");
        assert_eq!(version(EVERY_KEY.as_bytes()), version(EVERY_KEY.to_string().as_bytes()));
        assert_ne!(version(EVERY_KEY.as_bytes()), version(EVERY_KEY.replace("35", "36").as_bytes()));
        assert_ne!(version(b"a"), version(b"a\n"), "a byte added");
        let f = scratch("version");
        let k = Keeper::new(f.clone(), None);
        k.look();
        assert_eq!(k.report().version, version(b""), "no file");
        std::fs::write(&f, EVERY_KEY).unwrap();
        k.look();
        let at = k.report().version;
        assert_eq!(at, version(EVERY_KEY.as_bytes()));
        std::fs::write(&f, EVERY_KEY).unwrap();
        k.look_now();
        assert_eq!(k.report().version, at, "written again, the same bytes");
        std::fs::write(&f, EVERY_KEY.replace("mon", "tue")).unwrap();
        k.look_now();
        assert_ne!(k.report().version, at);
    }

    /// A job's params as core sends them, from NodeSettings' standard JSON.
    fn job(settings: Value, mask: &[&str], version: Option<&str>) -> NodeSettingsUpdateParams {
        let mut p = json!({"settings": settings, "updateMask": mask});
        if let Some(v) = version {
            p["version"] = v.into();
        }
        jobparams::params(&p).unwrap()
    }

    /// A file of `text`, its keeper, and its version.
    fn file(name: &str, text: &str) -> (PathBuf, Arc<Keeper>, String) {
        let f = scratch(name);
        std::fs::write(&f, text).unwrap();
        let k = Keeper::new(f.clone(), None);
        k.look();
        (f.clone(), k, version(&std::fs::read(&f).unwrap()))
    }

    fn done(out: &Outcome) -> &Value {
        assert_eq!(out.status, "done", "{}", out.message);
        out.result.as_ref().unwrap()
    }

    /// A version that isn't the file's: failed, nothing written, and the file as it is in the result.
    #[test]
    fn an_older_copy_is_a_conflict() {
        let (f, k, at) = file("conflict", "[keep_awake]\nmode = \"always\"\n");
        let out = update(
            &f,
            &k,
            &job(json!({"keepAwake": {"mode": "MODE_OFF"}}), &["keep_awake.mode"], Some("0123456789abcdef")),
        );
        assert_eq!((out.status, out.message.as_str()), ("failed", CHANGED));
        let r = out.result.unwrap();
        assert_eq!(r["conflict"], true);
        assert_eq!(r["version"], at.as_str());
        assert_eq!(r["settings"], json!({"keep_awake": {"mode": "always"}}), "the file as it is");
        assert_eq!(r["awake"]["mode"], "always");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "[keep_awake]\nmode = \"always\"\n", "nothing written");
    }

    /// Each kind of mask: one key set, a message replaced whole, one taken off; and the file written whole with its
    /// notes, the other keys kept, then the keeper's look in the answer.
    #[test]
    fn a_mask_sets_replaces_and_takes_off() {
        let (f, k, at) = file("mask", EVERY_KEY);
        // set one: the rest stays
        let out = update(&f, &k, &job(json!({"keepAwake": {"mode": "MODE_ALWAYS"}}), &["keep_awake.mode"], Some(&at)));
        let r = done(&out);
        let written = std::fs::read(&f).unwrap();
        assert_eq!(r["version"], version(&written).as_str());
        assert_ne!(r["version"], at.as_str());
        assert_eq!(r["conflict"], Value::Null, "false: left out");
        let t = nodetoml::read(&f).unwrap();
        assert_eq!(t.keep_awake.mode, Some(nodetoml::Mode::Always));
        let mut want = read(EVERY_KEY);
        want.keep_awake.mode = Some(nodetoml::Mode::Always);
        assert_eq!(t, want, "only the mode changed");
        assert_eq!(r["settings"]["keep_awake"]["mode"], "always");
        assert_eq!(r["settings"]["disk_warn_gb"], 30);
        // the session lets it sleep: the keeper's look after the write says so
        assert_eq!((r["awake"]["mode"].as_str(), r["awake"]["holding"].as_bool()), (Some("off"), None));
        // the file as nodetoml writes it: every key's notes
        let text = String::from_utf8(written).unwrap();
        assert!(
            text.starts_with("# This machine's node settings: `pointman config set node.<key>` changes one"),
            "{text}"
        );
        assert!(text.contains("#   default: off\nmode = \"always\"\n"), "{text}");
        assert!(text.contains("# When to keep this machine awake: off (the system decides), working"), "{text}");
        assert!(text.contains("#   takes:   GB, 0 or more\n#   default: 50\ndisk_warn_gb = 30\n"), "{text}");

        // a message replaced whole: the session's why and until go with the old one
        let at = r["version"].as_str().unwrap().to_string();
        let session = json!({"awake": true, "until": "2099-11-01T09:00:00Z", "by": {"name": "loupe"}});
        let out = update(&f, &k, &job(json!({"keepAwake": {"session": session}}), &["keep_awake.session"], Some(&at)));
        let r = done(&out);
        let s = nodetoml::read(&f).unwrap().keep_awake.session.unwrap();
        assert_eq!((s.awake, s.by.as_deref(), s.why.as_deref()), (true, Some("loupe"), None));
        assert_eq!(s.until.map(|u| u.to_string()).as_deref(), Some("2099-11-01T09:00:00Z"));
        assert_eq!(
            r["settings"]["keep_awake"]["session"],
            json!({"awake": true, "until": "2099-11-01T09:00:00Z", "by": "loupe"})
        );
        assert_eq!(
            (r["awake"]["mode"].as_str(), r["awake"]["until"].as_str()),
            (Some("always"), Some("2099-11-01T09:00:00Z"))
        );

        // [keep_awake] whole: what it leaves out goes, the disk's keys stay
        let at = r["version"].as_str().unwrap().to_string();
        let out = update(&f, &k, &job(json!({"keepAwake": {"mode": "MODE_WORKING"}}), &["keep_awake"], Some(&at)));
        done(&out);
        let t = nodetoml::read(&f).unwrap();
        let mode_only = nodetoml::KeepAwakeToml { mode: Some(nodetoml::Mode::Working), ..Default::default() };
        assert_eq!((t.keep_awake, t.disk_warn_gb, t.disk_fail_gb), (mode_only, Some(30.0), Some(7.5)));

        // taken off: unset in `settings`, so at its default; with no version, over whatever the file holds
        let out = update(&f, &k, &job(json!({}), &["disk_warn_gb", "keep_awake.mode"], None));
        let r = done(&out);
        let t = nodetoml::read(&f).unwrap();
        assert_eq!((t.disk_warn_gb, t.keep_awake.mode, t.disk_fail_gb), (None, None, Some(7.5)));
        assert_eq!(r["settings"], json!({"disk_fail_gb": 7.5}));
        assert!(std::fs::read_to_string(&f).unwrap().contains("\n# disk_warn_gb = 50\n"), "back at its default");
    }

    /// A path that isn't NodeSettings', and a value outside its limits: refused in the file's words, nothing written.
    #[test]
    fn a_bad_path_or_value_is_refused_and_nothing_written() {
        let (f, k, at) = file("refused", EVERY_KEY);
        let refused = |settings: Value, mask: &[&str]| {
            let out = update(&f, &k, &job(settings, mask, Some(&at)));
            assert_eq!((out.status, out.result.is_none()), ("failed", true), "{mask:?}: {}", out.message);
            assert_eq!(std::fs::read_to_string(&f).unwrap(), EVERY_KEY, "{mask:?}: nothing written");
            out.message
        };
        for path in [
            "keep_awake.colour",
            "keep_awake.windows.days",
            "keep_awake.session.by.name",
            "keep_awake.linger.seconds",
            "",
            "disk",
        ] {
            let e = refused(json!({}), &[path]);
            assert_eq!(e, format!("update_mask: {path:?} isn't one of node.toml's settings (NodeSettings' fields)"));
        }
        // every path is checked before one is taken
        refused(json!({"keepAwake": {"mode": "MODE_OFF"}}), &["keep_awake.mode", "keep_awake.mood"]);
        assert_eq!(refused(json!({}), &[]), "update_mask names nothing to change");
        assert_eq!(
            refused(json!({"keepAwake": {"stopBelowPercent": 101}}), &["keep_awake.stop_below_percent"]),
            "keep_awake.stop_below_percent = 101: it takes percent, from 0 to 100"
        );
        assert_eq!(refused(json!({"diskWarnGb": -5}), &["disk_warn_gb"]), "disk_warn_gb = -5: it takes GB, 0 or more");
        assert_eq!(
            refused(json!({"diskFailGb": "NaN"}), &["disk_fail_gb"]),
            "disk_fail_gb = NaN: it takes GB, 0 or more"
        );
        assert_eq!(
            refused(json!({"keepAwake": {"linger": "-5s"}}), &["keep_awake.linger"]),
            "keep_awake.linger = \"-5s\": it takes a time: 90s, 10m, 1h30m"
        );
        let window = json!({"days": ["WEEKDAY_MON"], "from": "8am", "to": "23:00"});
        assert!(refused(json!({"keepAwake": {"windows": [window]}}), &["keep_awake.windows"])
            .starts_with("keep_awake.windows[].from = \"8am\""));
        let no_days = json!({"from": "08:00", "to": "23:00"});
        assert!(refused(json!({"keepAwake": {"windows": [no_days]}}), &["keep_awake.windows"])
            .starts_with("keep_awake.windows[].days = []"));
        assert!(refused(
            json!({"keepAwake": {"session": {"why": "x".repeat(201), "awake": true}}}),
            &["keep_awake.session"]
        )
        .contains("at most 200 characters"));
        assert!(refused(
            json!({"keepAwake": {"session": {"awake": true, "by": {"id": "mem_5"}}}}),
            &["keep_awake.session"]
        )
        .starts_with("keep_awake.session.by: {\"id\":\"mem_5\"} isn't a handle"));
        // a session's key alone, where none runs: its `awake` first, in the file's words
        let (g, k2, at2) = file("noawake", "");
        let out = update(
            &g,
            &k2,
            &job(json!({"keepAwake": {"session": {"why": "x"}}}), &["keep_awake.session.why"], Some(&at2)),
        );
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("[keep_awake.session] needs `awake = true`"), "{}", out.message);
        assert_eq!(std::fs::read_to_string(&g).unwrap(), "");
    }

    /// A file that doesn't read (a typo in a value, broken TOML, bytes that aren't UTF-8), at its version or with none:
    /// refused in the file's words, left byte for byte, and answered with its version and what keeping the machine
    /// awake comes to, but no settings. No file at all is its defaults, and the change.
    #[test]
    fn a_file_that_doesn_t_read_is_refused_and_left_byte_for_byte() {
        let session = json!({"awake": true, "until": "2099-11-01T09:00:00Z", "by": {"name": "loupe"}});
        let typo: &[u8] = b"disk_warn_gb = 30\n\n[keep_awake]\nmode = \"alwasy\"\n";
        let broken: &[u8] = b"disk_warn_gb = 30\n\n[keep_awake\nmode = \"always\"\n";
        let not_utf8: &[u8] = b"disk_warn_gb = 30\n# caf\xe9\n";
        for (name, bytes) in [("typo", typo), ("broken", broken), ("bytes", not_utf8)] {
            let f = scratch(&format!("unread-{name}"));
            std::fs::write(&f, bytes).unwrap();
            let k = Keeper::new(f.clone(), None);
            k.look();
            let at = version(bytes);
            let why = nodetoml::read(&f).unwrap_err();
            for v in [Some(at.as_str()), None] {
                let out = update(&f, &k, &job(json!({"keepAwake": {"session": session}}), &["keep_awake.session"], v));
                assert_eq!(out.status, "failed", "{name}");
                assert_eq!(out.message, format!("{UNREAD}: {why}"), "{name}");
                let r = out.result.unwrap();
                assert_eq!(r["settings"], Value::Null, "{name}: no settings");
                assert_eq!(r["version"], at.as_str(), "{name}");
                assert_eq!(r["conflict"], Value::Null, "{name}: not a conflict");
                assert_eq!(r["awake"], jobparams::value(&k.status()), "{name}");
                assert_eq!(std::fs::read(&f).unwrap(), bytes, "{name}: left byte for byte");
            }
        }

        // no file: its defaults, and the change
        let g = scratch("unread-none");
        let k = Keeper::new(g.clone(), None);
        k.look();
        let out = update(&g, &k, &job(json!({"diskWarnGb": 40}), &["disk_warn_gb"], Some(&version(b""))));
        assert_eq!(done(&out)["settings"], json!({"disk_warn_gb": 40}));
        let t = nodetoml::read(&g).unwrap();
        assert_eq!(t, NodeToml { disk_warn_gb: Some(40.0), ..Default::default() });
    }

    /// The fixture's job (proto/fixtures/jobs/node.settings.update.json), as the stream carries it: written as the
    /// file writes its keys, and answered in the fixture's result's shape.
    #[test]
    fn the_fixture_s_job_as_core_sends_it() {
        let (f, k, at) = file("fixture", "");
        let mut typed = crate::jobs::fixture(KIND)["typed"].clone();
        let p = &mut typed["nodeSettingsUpdate"];
        p["version"] = at.as_str().into();
        // a session that's still on whenever the test runs (the fixture's ends at 09:00 on 1 Nov 2026)
        p["settings"]["keepAwake"]["session"]["until"] = "2099-11-01T09:00:00Z".into();
        let cmd = Command {
            id: 7,
            kind: KIND.into(),
            params: jobparams::params_of(&serde_json::from_value(typed).unwrap()),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let s = Settings::new(f.clone(), k.clone());
        let out = tokio::runtime::Runtime::new().unwrap().block_on(s.perform(&cmd));
        let r = done(&out);
        let mut want = crate::jobs::fixture(KIND)["params"]["settings"].clone();
        want["keep_awake"]["session"]["until"] = "2099-11-01T09:00:00Z".into();
        assert_eq!(r["settings"], want);
        let keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["settings", "version", "awake"]);
        // its clock in this machine's zone, so only its words
        let why = r["awake"]["why"].as_str().unwrap();
        assert!(why.starts_with("until ") && why.ends_with(" (@james: rendering the cut)"), "{why}");
        assert_eq!(r["awake"]["mode"], "always", "the session's, after the keeper's look");
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("\nmode = \"schedule\"\n") && text.contains("\nlinger = \"15m\"\n"), "{text}");
        assert!(
            text.contains("[[keep_awake.windows]]\ndays = [\"mon\", \"fri\"]\nfrom = \"08:00\"\nto = \"23:00\"\n"),
            "{text}"
        );
        assert!(text.contains("[keep_awake.session]\n"), "{text}");
        // the result reads back as its message
        let back = jobparams::result_pb(KIND, r).unwrap().unwrap();
        assert!(matches!(
            back.kind,
            Some(crate::types::pointman::v1::__buffa::oneof::job_result::Kind::NodeSettingsUpdate(_))
        ));
    }

    fn frames(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<Value> {
        std::iter::from_fn(|| rx.try_recv().ok()).map(|f| serde_json::from_str(&f).unwrap()).collect()
    }

    /// The report: in an update when the file changes (a hand edit, seen at the keeper's next look), at most every
    /// 2 s, and in the hello; not for nothing new, nor for `until` moving under a minute.
    #[test]
    fn the_report_goes_when_the_file_changes() {
        let (f, k, at) = file("report", "[keep_awake]\nmode = \"always\"\n");
        let stream = Stream::with_wait(Wait::from_millis(50), Default::default());
        let mut rx = stream.connect_for_test();
        let r = Reporter::new(stream.clone());
        let t0 = Instant::now();
        assert!(r.tick_at(k.report(), t0), "the first look's");
        let sent = frames(&mut rx);
        assert_eq!(sent.len(), 1);
        let offer = &sent[0]["update"]["offer"];
        assert_eq!(
            (offer["settingsVersion"].as_str(), offer["settings"].clone()),
            (Some(at.as_str()), json!({"keepAwake": {"mode": "MODE_ALWAYS"}}))
        );
        assert_eq!(
            (offer["awake"]["mode"].as_str(), offer["awake"]["why"].as_str()),
            (Some("MODE_ALWAYS"), Some("always"))
        );
        let (hello, _) = stream.hello("studio", "studio");
        let hello: Value = serde_json::from_str(&hello).unwrap();
        assert_eq!(hello["nodeHello"]["offer"]["settingsVersion"], at.as_str(), "the hello says it too");

        k.look();
        assert!(!r.tick_at(k.report(), t0 + Wait::from_secs(1)), "nothing new");
        // a hand edit: seen at the next look, sent once 2 s have gone since the last
        std::fs::write(&f, "[keep_awake]\nmode = \"working\"\n").unwrap();
        k.look();
        assert!(!r.tick_at(k.report(), t0 + Wait::from_millis(1500)), "within 2 s of the last");
        assert!(frames(&mut rx).is_empty());
        assert!(r.tick_at(k.report(), t0 + Wait::from_secs(2)), "the next look's");
        let sent = frames(&mut rx);
        let offer = &sent[0]["update"]["offer"];
        assert_eq!(offer["settings"]["keepAwake"]["mode"], "MODE_WORKING");
        assert_ne!(offer["settingsVersion"], at.as_str());
        assert_eq!(offer["awake"]["why"], "no work here");

        // `until` moving: under a minute from what was sent isn't news; a minute is
        let mut now = k.report();
        let until = |r: &mut SettingsReport, s: i64| {
            r.awake.as_mut().unwrap().until = Timestamp { seconds: s, ..Default::default() }.into();
        };
        until(&mut now, 1_793_523_600);
        assert!(r.tick_at(now.clone(), t0 + Wait::from_secs(6)), "an until where there was none");
        for (s, at, news) in
            [(30, 8, false), (59, 10, false), (-59, 12, false), (60, 14, true), (100, 16, false), (121, 18, true)]
        {
            until(&mut now, 1_793_523_600 + s);
            assert_eq!(r.tick_at(now.clone(), t0 + Wait::from_secs(at)), news, "until {s} s on");
        }
        // anything else in awake is
        now.awake.as_mut().unwrap().holding = true;
        assert!(r.tick_at(now.clone(), t0 + Wait::from_secs(20)));
        now.awake.as_mut().unwrap().others = vec!["caffeinate".into()];
        assert!(r.tick_at(now, t0 + Wait::from_secs(22)));
        assert_eq!(frames(&mut rx).len(), 5);
        // the whole offer each time: an extension's change carries the report too, and the report the kinds
        let kinds = Some(vec!["node_ping".to_string(), KIND.to_string()]);
        stream.change_offer(crate::proto::OfferChange { kinds, ..Default::default() });
        let offer = frames(&mut rx).remove(0)["update"]["offer"].clone();
        assert_eq!(offer["kinds"], json!(["node_ping", KIND]));
        assert_eq!(offer["awake"]["others"], json!(["caffeinate"]));
        assert!(offer["settingsVersion"].is_string());
    }
}
