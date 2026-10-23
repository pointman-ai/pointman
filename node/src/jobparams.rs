//! Each built-in job kind's params and result as its message in jobs.proto (TYPES-6), from and to today's JSON: what
//! core stores and the stream carries until the switch (TYPES-12). The twin of core's messageboard/typed/jobparams.py,
//! the same rules over buffa's descriptors; proto/fixtures/jobs/ holds one job of each kind both ways, and both sides'
//! tests read it.
//!
//! A kind's message is JobParams' (or JobResult's) member named for it, dots as underscores (secret.reveal is
//! secret_reveal); any other kind is an extension's command, kept whole in `extension`. Today's JSON has the same
//! fields under the same names. Where they differ, the type says how, or the field's `v1_form` does: an id is its text
//! (term_5) or core's number (12), a Timestamp RFC 3339 or unix seconds, a Duration seconds or milliseconds, an enum
//! its word in lower case (KIND_SHELL is shell). A null, an empty list and an empty map are the same as leaving the
//! field out. Readers skip what they don't know: a field, an enum's word, a kind.

use buffa::{ExtensionSet, MessageName};
use buffa_descriptor::{FieldDescriptor, FieldKind, MessageDescriptor, ScalarType, SingularKind};
use buffa_types::google::protobuf::{Duration, Timestamp};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Map, Value};

use crate::types::pointman::v1::{JobParams, JobResult, V1Form, __buffa::ext};
use crate::types::pool;

/// The member an extension's own kind goes in.
pub const EXTENSION: &str = "extension";
const FREE: [&str; 3] = ["google.protobuf.Struct", "google.protobuf.Value", "google.protobuf.ListValue"];

/// The JobParams and JobResult member a kind's message is: its name, dots as underscores.
pub fn member(kind: &str) -> String {
    kind.replace('.', "_")
}

fn message(full_name: &str) -> &'static MessageDescriptor {
    pool().message_by_name(full_name).unwrap_or_else(|| panic!("{full_name} is in the built-in descriptors"))
}

/// A kind with its own message (not an extension's command).
pub fn built_in(kind: &str) -> bool {
    kind != EXTENSION && message(JobParams::FULL_NAME).field_by_name(&member(kind)).is_some()
}

fn form(f: &FieldDescriptor) -> i32 {
    f.options().and_then(|o| o.extension(&ext::V1_FORM)).unwrap_or(0)
}

fn is_id(m: &MessageDescriptor) -> bool {
    m.full_name().starts_with("pointman.")
        && m.full_name().ends_with("Id")
        && m.fields().len() == 1
        && m.fields()[0].name() == "value"
        && matches!(m.fields()[0].kind(), FieldKind::Singular(SingularKind::Scalar(ScalarType::String)))
}

fn camel(name: &str) -> String {
    let mut out = String::new();
    for (i, word) in name.split('_').enumerate() {
        let mut chars = word.chars();
        match chars.next() {
            Some(c) if i > 0 => out.extend(c.to_uppercase().chain(chars)),
            Some(c) => out.extend(std::iter::once(c).chain(chars)),
            None => {}
        }
    }
    out
}

/// A field's name in today's JSON: its own, or the JSON name it was given (`from`, `for`).
fn key(f: &FieldDescriptor) -> &str {
    if f.json_name() != camel(f.name()) {
        f.json_name()
    } else {
        f.name()
    }
}

fn field<'a>(m: &'a MessageDescriptor, key: &str) -> Option<&'a FieldDescriptor> {
    m.field_by_name(key).or_else(|| m.fields().iter().find(|f| f.json_name() == key))
}

fn enum_prefix(kind: SingularKind) -> Option<String> {
    let SingularKind::Enum(idx) = kind else { return None };
    let first = pool().enumeration(idx).values().first()?.name();
    Some(first.strip_suffix("UNSPECIFIED").unwrap_or(first).to_string())
}

fn split(x: f64) -> (i64, i32) {
    let s = x.floor();
    let n = ((x - s) * 1e9).round();
    if n >= 1e9 {
        (s as i64 + 1, 0)
    } else {
        (s as i64, n as i32)
    }
}

fn number(s: i64, n: i32) -> Value {
    if n == 0 {
        json!(s)
    } else {
        json!(s as f64 + f64::from(n) / 1e9)
    }
}

/// A whole number as an integer: today's JSON has 3, not 3.0.
fn ints(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 => json!(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(items) => Value::Array(items.into_iter().map(ints).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, ints(v))).collect()),
        v => v,
    }
}

fn whole(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
}

fn standard_value(f: &FieldDescriptor, kind: SingularKind, v: &Value) -> Option<Value> {
    match kind {
        SingularKind::Message(idx) => {
            let m = pool().message(idx);
            match m.full_name() {
                name if FREE.contains(&name) => Some(v.clone()),
                "google.protobuf.Timestamp" => match v {
                    Value::String(_) => Some(v.clone()),
                    Value::Number(n) => {
                        let (seconds, nanos) = split(n.as_f64()?);
                        serde_json::to_value(Timestamp { seconds, nanos, ..Default::default() }).ok()
                    }
                    _ => None,
                },
                "google.protobuf.Duration" => {
                    let Value::Number(n) = v else { return None };
                    let (seconds, nanos) = if form(f) == V1Form::V1_FORM_MILLISECONDS as i32 {
                        let ms = n.as_f64()? as i64;
                        (ms.div_euclid(1000), (ms.rem_euclid(1000) * 1_000_000) as i32)
                    } else {
                        split(n.as_f64()?)
                    };
                    serde_json::to_value(Duration { seconds, nanos, ..Default::default() }).ok()
                }
                _ if is_id(m) => match v {
                    Value::String(s) => Some(json!({"value": s})),
                    Value::Number(_) => {
                        let prefix = m.options().and_then(|o| o.extension(&ext::ID_PREFIX)).unwrap_or_default();
                        Some(json!({"value": format!("{prefix}_{}", whole(v)?)}))
                    }
                    _ => None,
                },
                _ => match v {
                    Value::Object(_) => Some(standard(m, v)),
                    _ => None,
                },
            }
        }
        SingularKind::Enum(idx) => {
            let name = format!("{}{}", enum_prefix(kind)?, v.as_str()?.to_uppercase());
            pool().enumeration(idx).value_by_name(&name).map(|_| Value::String(name))
        }
        SingularKind::Scalar(_) => Some(v.clone()),
    }
}

fn is_message(kind: SingularKind) -> bool {
    matches!(kind, SingularKind::Message(idx) if !FREE.contains(&pool().message(idx).full_name()))
}

fn standard_field(f: &FieldDescriptor, v: &Value) -> Option<Value> {
    match f.kind() {
        FieldKind::Map { value, .. } => {
            let mut out = Map::new();
            for (k, x) in v.as_object()? {
                let got = if x.is_null() && is_message(value) { Some(json!({})) } else { standard_value(f, value, x) };
                if let Some(got) = got {
                    out.insert(k.clone(), got);
                }
            }
            Some(Value::Object(out))
        }
        FieldKind::List(kind) => {
            Some(Value::Array(v.as_array()?.iter().filter_map(|x| standard_value(f, kind, x)).collect()))
        }
        FieldKind::Singular(kind) => standard_value(f, kind, v),
    }
}

/// Today's JSON for message `m` as its standard JSON: unknown fields and nulls left out (a Value's null kept).
pub fn standard(m: &MessageDescriptor, today: &Value) -> Value {
    let mut out = Map::new();
    for (k, v) in today.as_object().into_iter().flatten() {
        let Some(f) = field(m, k) else { continue };
        let value_typed = matches!(f.kind(), FieldKind::Singular(SingularKind::Message(idx))
            if pool().message(idx).full_name() == "google.protobuf.Value");
        if v.is_null() && !value_typed {
            continue;
        }
        if let Some(got) = standard_field(f, v) {
            out.insert(f.json_name().to_string(), got);
        }
    }
    Value::Object(out)
}

fn today_value(f: &FieldDescriptor, kind: SingularKind, v: Value) -> Value {
    match kind {
        SingularKind::Message(idx) => {
            let m = pool().message(idx);
            match m.full_name() {
                name if FREE.contains(&name) => ints(v),
                "google.protobuf.Timestamp" if form(f) == V1Form::V1_FORM_UNIX_SECONDS as i32 => {
                    match serde_json::from_value::<Timestamp>(v.clone()) {
                        Ok(t) => number(t.seconds, t.nanos),
                        Err(_) => v,
                    }
                }
                "google.protobuf.Timestamp" => v,
                "google.protobuf.Duration" => match serde_json::from_value::<Duration>(v.clone()) {
                    Ok(d) if form(f) == V1Form::V1_FORM_MILLISECONDS as i32 => {
                        json!(d.seconds * 1000 + i64::from(d.nanos) / 1_000_000)
                    }
                    Ok(d) => number(d.seconds, d.nanos),
                    Err(_) => v,
                },
                _ if is_id(m) => {
                    let text = v.get("value").and_then(Value::as_str).unwrap_or_default();
                    match text.rsplit_once('_').and_then(|(_, n)| n.parse::<i64>().ok()) {
                        Some(n) if form(f) == V1Form::V1_FORM_NUMBER as i32 => json!(n),
                        _ => json!(text),
                    }
                }
                _ => today(m, v),
            }
        }
        SingularKind::Enum(_) => match (v.as_str(), enum_prefix(kind)) {
            (Some(name), Some(prefix)) => json!(name.strip_prefix(&prefix).unwrap_or(name).to_lowercase()),
            _ => v,
        },
        SingularKind::Scalar(
            ScalarType::Int64 | ScalarType::Sint64 | ScalarType::Sfixed64 | ScalarType::Uint64 | ScalarType::Fixed64,
        ) => match &v {
            Value::String(s) => s.parse::<i64>().map(|n| json!(n)).or_else(|_| s.parse::<u64>().map(|n| json!(n))).unwrap_or(v),
            _ => v,
        },
        SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => ints(v),
        SingularKind::Scalar(_) => v,
    }
}

/// Message `m`'s standard JSON (as buffa writes it) as today's JSON.
pub fn today(m: &MessageDescriptor, standard: Value) -> Value {
    let Value::Object(o) = standard else { return json!({}) };
    let mut out = Map::new();
    for (k, v) in o {
        let Some(f) = field(m, &k) else { continue };
        let got = match f.kind() {
            FieldKind::Map { value, .. } => Value::Object(
                v.as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, x)| {
                        let empty = x.as_object().is_some_and(Map::is_empty) && is_message(value);
                        (k.clone(), if empty { Value::Null } else { today_value(f, value, x.clone()) })
                    })
                    .collect(),
            ),
            FieldKind::List(kind) => {
                Value::Array(v.as_array().into_iter().flatten().map(|x| today_value(f, kind, x.clone())).collect())
            }
            FieldKind::Singular(kind) => today_value(f, kind, v),
        };
        out.insert(key(f).to_string(), got);
    }
    Value::Object(out)
}

fn one(key: &str, v: Value) -> Value {
    Value::Object(Map::from_iter([(key.to_string(), v)]))
}

fn holder_pb<T: DeserializeOwned + MessageName>(kind: &str, today: &Value) -> Result<Option<T>, String> {
    let holder = message(T::FULL_NAME);
    let wrapped = if built_in(kind) {
        let Some(f) = holder.field_by_name(&member(kind)) else { return Ok(None) };
        let FieldKind::Singular(SingularKind::Message(idx)) = f.kind() else { return Ok(None) };
        one(f.json_name(), standard(pool().message(idx), today))
    } else {
        one(EXTENSION, if today.is_object() { today.clone() } else { json!({}) })
    };
    serde_json::from_value(wrapped).map(Some).map_err(|e| format!("the {kind} job's {}: {e}", T::NAME))
}

fn holder_value<T: Serialize + MessageName>(msg: &T) -> Value {
    let holder = message(T::FULL_NAME);
    let Ok(Value::Object(o)) = serde_json::to_value(msg) else { return json!({}) };
    let Some((k, v)) = o.into_iter().next() else { return json!({}) };
    match field(holder, &k).map(|f| (f.name(), f.kind())) {
        Some((EXTENSION, _)) => ints(v),
        Some((_, FieldKind::Singular(SingularKind::Message(idx)))) => today(pool().message(idx), v),
        _ => json!({}),
    }
}

/// A job's params as today's JSON has them, typed: its kind's message, or an extension's own, whole.
pub fn params_pb(kind: &str, today: &Value) -> Result<JobParams, String> {
    holder_pb::<JobParams>(kind, today).map(Option::unwrap_or_default)
}

/// Typed params as today's JSON.
pub fn params_value(p: &JobParams) -> Value {
    holder_value(p)
}

/// A job's result as today's JSON has it, typed; none for a built-in kind that gives nothing.
pub fn result_pb(kind: &str, today: &Value) -> Result<Option<JobResult>, String> {
    holder_pb::<JobResult>(kind, today)
}

/// A typed result as today's JSON.
pub fn result_value(r: &JobResult) -> Value {
    holder_value(r)
}

/// One kind's own message from today's JSON (a job's params, or what it gives back): `params::<SpawnParams>(&p)`.
pub fn params<T: DeserializeOwned + MessageName>(today: &Value) -> Result<T, String> {
    serde_json::from_value(standard(message(T::FULL_NAME), today)).map_err(|e| format!("{}: {e}", T::NAME))
}

/// One kind's own message as today's JSON: a result to report, or params to send on.
pub fn value<T: Serialize + MessageName>(msg: &T) -> Value {
    today(message(T::FULL_NAME), serde_json::to_value(msg).unwrap_or_else(|_| json!({})))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::types::pointman::v1::*;

    /// Today's JSON without what's the same as leaving it out (nulls, empty lists and maps), whole numbers as ints.
    fn bare(v: &Value) -> Value {
        match v {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), bare(v)))
                    .filter(|(_, v)| {
                        !v.is_null() && v != &json!([]) && v != &json!({})
                    })
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(bare).collect()),
            v => ints(v.clone()),
        }
    }

    fn fixtures() -> Vec<(String, Value)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/jobs");
        let mut out: Vec<(String, Value)> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .map(|e| {
                let job: Value = serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap();
                (job["kind"].as_str().unwrap().to_string(), job)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Every fixture, as core's tests read it too: today's JSON to the kind's message is the standard JSON core's
    /// Python wrote, and back is today's JSON again.
    #[test]
    fn every_kind_both_ways_as_core_has_them() {
        let jobs = fixtures();
        assert_eq!(jobs.len(), 36);
        for (kind, job) in &jobs {
            assert!(built_in(kind), "{kind}");
            let typed = params_pb(kind, &job["params"]).unwrap();
            assert_eq!(serde_json::to_value(&typed).unwrap(), job["typed"], "{kind}'s params");
            let back: JobParams = serde_json::from_value(job["typed"].clone()).unwrap();
            assert_eq!(bare(&params_value(&back)), bare(&job["params"]), "{kind}'s params back");
            match job.get("result") {
                Some(result) => {
                    let typed = result_pb(kind, result).unwrap().expect("a kind with a result");
                    assert_eq!(serde_json::to_value(&typed).unwrap(), job["typedResult"], "{kind}'s result");
                    let back: JobResult = serde_json::from_value(job["typedResult"].clone()).unwrap();
                    assert_eq!(bare(&result_value(&back)), bare(result), "{kind}'s result back");
                }
                None => assert_eq!(result_pb(kind, &json!({})).unwrap(), None, "{kind} gives nothing"),
            }
        }
    }

    #[test]
    fn one_kinds_message_and_the_forms_today_has() {
        let wake: AgentWakeParams = params(&fixtures().into_iter().find(|j| j.0 == "agent.wake").unwrap().1["params"])
            .unwrap();
        assert_eq!((wake.run_id.value.as_str(), wake.thread.value.as_str()), ("run_3301", "thr_18120"));
        assert_eq!(wake.session.how, Some(agent_wake_params::session::How::HOW_RESUME.into()));
        let seal = &wake.mcp_records[0].secrets;
        assert_eq!(seal["docs_token"].secret_id.value, "sec_77");
        assert!(seal["spare"].sealed.is_none(), "null: no seal here");
        let ping: NodePingParams = params(&json!({"delay_ms": 1500})).unwrap();
        assert_eq!((ping.delay_ms.seconds, ping.delay_ms.nanos), (1, 500_000_000));
        assert_eq!(value(&ping), json!({"delay_ms": 1500}));
        let open: TerminalOpenParams =
            params(&json!({"terminal": "term_8", "kind": "shell", "driver_until": 1792753860, "rows": 40})).unwrap();
        assert_eq!((open.driver_until.seconds, open.rows), (1_792_753_860, Some(40)));
        assert_eq!(value(&open), json!({"terminal": "term_8", "kind": "shell", "rows": 40, "driver_until": 1792753860}));
        // the node takes a secret's text too, and the apps' ids come as doubles
        let reveal: SecretRevealParams = params(&json!({"secret": "sec_9"})).unwrap();
        assert_eq!(reveal.secret.value, "sec_9");
        let publish: PublishParams = params(&json!({"path": "a", "channel_id": 61.0})).unwrap();
        assert_eq!(publish.channel_id.value, "ch_61");
        assert_eq!(value(&publish), json!({"path": "a", "channel_id": 61}));
    }

    #[test]
    fn open_lists_skip_the_unknown() {
        // an extension's own kind is kept whole, never refused
        let got = params_pb("rota.status", &json!({"week": 43, "who": ["scene"]})).unwrap();
        assert!(matches!(got.kind, Some(__buffa::oneof::job_params::Kind::Extension(_))));
        assert_eq!(params_value(&got), json!({"week": 43, "who": ["scene"]}));
        assert!(!built_in("rota.status") && !built_in(EXTENSION));
        // a field or a word a later core may send is skipped
        let got = params_pb("terminal.drive", &json!({"terminal": "term_1", "op": "scroll", "lines": 5, "x": 1}))
            .unwrap();
        assert_eq!(params_value(&got), json!({"terminal": "term_1", "lines": 5}));
        // a value of the wrong type isn't the kind's
        assert!(params::<SpawnParams>(&json!({"handle": 7})).is_err());
    }
}
