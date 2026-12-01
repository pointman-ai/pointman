//! Each built-in job kind's params and result as its message in jobs.proto (TYPES-6), and today's JSON for them. The
//! stream carries a job's params as JobParams in the standard JSON (TYPES-12): [`params_of`] gives a command its kind's
//! message from them, and [`params`] reads that. Today's JSON stays where /v1/node keeps its shapes: a job's result
//! (`PATCH /v1/node/requests/{id}`, [`value`]), core's answers there and the local socket's lines ([`v1`]); and
//! [`params_pb`] turns a test's job in today's JSON into the wire's, for the tests' stand-in core. The twin of core's
//! messageboard/typed/jobparams.py, the same rules over buffa's descriptors, shared by the node and the Rust core;
//! proto/fixtures/jobs/ holds one job of each kind both ways, and both sides' tests read it.
//!
//! A kind's message is JobParams' (or JobResult's) member named for it, dots as underscores (secret.reveal is
//! secret_reveal); any other kind is an extension's command, kept whole in `extension`. Today's JSON has the same
//! fields under the same names, or the name a field's `v1_key` gives (an agent's `handle`). Where they differ, the type
//! says how, or the field's `v1_form` does: a reference (TYPES-20) is one word, its id's text (term_5) or core's
//! number (12), or a named kind's name (a stored handle, scene: `{"name": "scene"}`), a Timestamp RFC 3339 or unix
//! seconds, a Duration seconds or milliseconds, an enum its word in lower case (KIND_SHELL is shell). A null, an empty
//! list and an empty map are the same as leaving the field out. Readers skip what they don't know: a field, an enum's
//! word, a kind.

use buffa::{ExtensionSet, MessageName};
use buffa_descriptor::{FieldDescriptor, FieldKind, MessageDescriptor, ScalarType, SingularKind};
use buffa_types::google::protobuf::{Duration, Timestamp};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Map, Value};

use crate::pointman::v1::{__buffa::ext, JobParams, JobResult, V1Form};
use crate::pool;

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

/// One kind's Ref (refs.proto, TYPES-20): its `id`, and its `name` when the kind has one.
fn is_ref(m: &MessageDescriptor) -> bool {
    m.full_name().starts_with("pointman.v1.")
        && m.full_name().ends_with("Ref")
        && m.fields().first().is_some_and(|f| f.name() == "id")
}

/// Text shaped like an id (`ch_5`), which a name never is (refs.toml's rule).
fn id_shaped(s: &str) -> bool {
    s.split_once('_').is_some_and(|(kind, n)| {
        !kind.is_empty()
            && kind.bytes().all(|b| b.is_ascii_lowercase())
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    })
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

fn v1_key(f: &FieldDescriptor) -> Option<String> {
    f.options().and_then(|o| o.extension(&ext::V1_KEY)).filter(|k| !k.is_empty())
}

/// A field's name in today's JSON: the one its `v1_key` says (`handle` for an agent), else its own, or the JSON name it
/// was given (`for`).
fn key(f: &FieldDescriptor) -> String {
    match v1_key(f) {
        Some(k) => k,
        None if f.json_name() != camel(f.name()) => f.json_name().to_string(),
        None => f.name().to_string(),
    }
}

/// A field by its name in the standard JSON.
fn field<'a>(m: &'a MessageDescriptor, key: &str) -> Option<&'a FieldDescriptor> {
    m.field_by_name(key).or_else(|| m.fields().iter().find(|f| f.json_name() == key))
}

/// A field by its name in today's JSON: its `v1_key` first, so secret.reveal's `secret` is its secret_version (and
/// `name` its secret), never the field named `secret`; else its own name, for one without a `v1_key`.
fn today_field<'a>(m: &'a MessageDescriptor, k: &str) -> Option<&'a FieldDescriptor> {
    m.fields()
        .iter()
        .find(|f| key(f) == k)
        .or_else(|| m.fields().iter().find(|f| v1_key(f).is_none() && (f.name() == k || f.json_name() == k)))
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

/// What a field's standard JSON is, or why it isn't one: skipped when reading leniently, refused (naming the field)
/// when strict. `Ok(None)`: skipped.
type Got = Result<Option<Value>, String>;

fn bad(path: &str, v: &Value, wanted: &str, strict: bool) -> Got {
    if strict {
        Err(format!("{path}: {v} isn't {wanted}"))
    } else {
        Ok(None)
    }
}

fn words(kind: SingularKind) -> String {
    let SingularKind::Enum(idx) = kind else { return String::new() };
    let prefix = enum_prefix(kind).unwrap_or_default();
    let values = pool().enumeration(idx).values();
    let names: Vec<String> =
        values.iter().skip(1).map(|e| e.name().strip_prefix(&prefix).unwrap_or(e.name()).to_lowercase()).collect();
    format!("one of {}", names.join(", "))
}

fn scalar_fits(t: ScalarType, v: &Value) -> bool {
    match t {
        ScalarType::String | ScalarType::Bytes => v.is_string(),
        ScalarType::Bool => v.is_boolean(),
        ScalarType::Double | ScalarType::Float => v.is_number(),
        ScalarType::Int64 | ScalarType::Sint64 | ScalarType::Sfixed64 | ScalarType::Uint64 | ScalarType::Fixed64 => {
            whole(v).is_some() || v.as_u64().is_some() || v.as_str().is_some_and(|s| s.parse::<i128>().is_ok())
        }
        _ => whole(v).is_some(),
    }
}

fn standard_value(f: &FieldDescriptor, kind: SingularKind, v: &Value, path: &str, strict: bool) -> Got {
    match kind {
        SingularKind::Message(idx) => {
            let m = pool().message(idx);
            match m.full_name() {
                name if FREE.contains(&name) => Ok(Some(v.clone())),
                "google.protobuf.Timestamp" => match v {
                    Value::String(_) => Ok(Some(v.clone())),
                    Value::Number(n) => {
                        let (seconds, nanos) = split(n.as_f64().unwrap_or_default());
                        Ok(serde_json::to_value(Timestamp { seconds, nanos, ..Default::default() }).ok())
                    }
                    _ => bad(path, v, "a time", strict),
                },
                "google.protobuf.Duration" => {
                    let ms = form(f) == V1Form::V1_FORM_MILLISECONDS as i32;
                    let Some(x) = v.as_f64() else {
                        return bad(
                            path,
                            v,
                            if ms { "a number of milliseconds" } else { "a number of seconds" },
                            strict,
                        );
                    };
                    let (seconds, nanos) = if ms {
                        let ms = x as i64;
                        (ms.div_euclid(1000), (ms.rem_euclid(1000) * 1_000_000) as i32)
                    } else {
                        split(x)
                    };
                    Ok(serde_json::to_value(Duration { seconds, nanos, ..Default::default() }).ok())
                }
                // a reference: an id (by its shape: a name never has it), or a named kind's name
                _ if is_ref(m) => match (v, whole(v)) {
                    (Value::String(s), _) if id_shaped(s) || m.field_by_name("name").is_none() => {
                        Ok(Some(json!({"id": s})))
                    }
                    // (a leading @ or # off: the wire has neither; core's jobparams.py the same)
                    (Value::String(s), _) => Ok(Some(json!({"name": s.strip_prefix(['@', '#']).unwrap_or(s)}))),
                    // core's number, for a kind whose id is a prefix and a number
                    (Value::Number(_), Some(n)) if m.options().and_then(|o| o.extension(&ext::ID_PREFIX)).is_some() => {
                        let prefix = m.options().and_then(|o| o.extension(&ext::ID_PREFIX)).unwrap_or_default();
                        Ok(Some(json!({"id": format!("{prefix}_{n}")})))
                    }
                    // (already typed: a test's job, or a later core's)
                    (Value::Object(_), _) => standard_in(m, v, path, strict).map(Some),
                    _ => bad(
                        path,
                        v,
                        if m.field_by_name("name").is_some() { "an id or a name" } else { "an id" },
                        strict,
                    ),
                },
                _ if v.is_object() => standard_in(m, v, path, strict).map(Some),
                _ => bad(path, v, "an object", strict),
            }
        }
        SingularKind::Enum(idx) => {
            let name = v.as_str().map(|w| format!("{}{}", enum_prefix(kind).unwrap_or_default(), w.to_uppercase()));
            match name {
                Some(name) if pool().enumeration(idx).value_by_name(&name).is_some() => Ok(Some(Value::String(name))),
                _ => bad(path, v, &words(kind), strict),
            }
        }
        SingularKind::Scalar(t) if scalar_fits(t, v) => Ok(Some(v.clone())),
        SingularKind::Scalar(t) => {
            let wanted = match t {
                ScalarType::String | ScalarType::Bytes => "text",
                ScalarType::Bool => "true or false",
                _ => "a number",
            };
            bad(path, v, wanted, strict)
        }
    }
}

fn is_message(kind: SingularKind) -> bool {
    matches!(kind, SingularKind::Message(idx) if !FREE.contains(&pool().message(idx).full_name()))
}

/// A list's items and a map's values: one that isn't what it should be is left out, as the node's readers have
/// always done (`filter_map(as_str)`); a list that isn't one is refused when strict.
fn standard_field(f: &FieldDescriptor, v: &Value, path: &str, strict: bool) -> Got {
    match f.kind() {
        FieldKind::Map { value, .. } => {
            let Some(o) = v.as_object() else { return bad(path, v, "an object", strict) };
            let mut out = Map::new();
            for (k, x) in o {
                let got = if x.is_null() && is_message(value) {
                    Ok(Some(json!({})))
                } else {
                    standard_value(f, value, x, &format!("{path}.{k}"), strict)
                };
                if let Ok(Some(got)) = got {
                    out.insert(k.clone(), got);
                }
            }
            Ok(Some(Value::Object(out)))
        }
        FieldKind::List(kind) => {
            let Some(items) = v.as_array() else { return bad(path, v, "a list", strict) };
            let got = items
                .iter()
                .enumerate()
                .filter_map(|(i, x)| standard_value(f, kind, x, &format!("{path}[{i}]"), strict).ok().flatten());
            Ok(Some(Value::Array(got.collect())))
        }
        FieldKind::Singular(kind) => standard_value(f, kind, v, path, strict),
    }
}

fn standard_in(m: &MessageDescriptor, today: &Value, at: &str, strict: bool) -> Result<Value, String> {
    let mut out = Map::new();
    for (k, v) in today.as_object().into_iter().flatten() {
        let Some(f) = today_field(m, k) else { continue };
        let value_typed = matches!(f.kind(), FieldKind::Singular(SingularKind::Message(idx))
            if pool().message(idx).full_name() == "google.protobuf.Value");
        if v.is_null() && !value_typed {
            continue;
        }
        let path = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
        if let Some(got) = standard_field(f, v, &path, strict)? {
            out.insert(f.json_name().to_string(), got);
        }
    }
    Ok(Value::Object(out))
}

/// Today's JSON for message `m` as its standard JSON: unknown fields, nulls and values of the wrong type left out (a
/// Value's null kept).
pub fn standard(m: &MessageDescriptor, today: &Value) -> Value {
    standard_in(m, today, "", false).unwrap_or_else(|_| json!({}))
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
                // a reference: its id's number (v1_form), a named kind's name, else its id
                _ if is_ref(m) => {
                    let half = |h: &str| v.get(h).and_then(Value::as_str).filter(|t| !t.is_empty());
                    let id = half("id").unwrap_or_default();
                    match id.rsplit_once('_').and_then(|(_, n)| n.parse::<i64>().ok()) {
                        Some(n) if form(f) == V1Form::V1_FORM_NUMBER as i32 => json!(n),
                        _ => json!(half("name").unwrap_or(id)),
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
            Value::String(s) => {
                s.parse::<i64>().map(|n| json!(n)).or_else(|_| s.parse::<u64>().map(|n| json!(n))).unwrap_or(v)
            }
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
        out.insert(key(f), got);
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

/// A job's params as today's JSON has them, typed: its kind's message, or an extension's own, whole. What isn't its
/// type is left out, never refused. The tests' stand-in core sends their jobs through it (`pointman frames typed`).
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

/// A job's params as its kind's reader takes them: the member of CommandFrame's JobParams that's set, in the standard
/// JSON (an extension's own kind, its Struct's object with whole numbers as integers, as its extension has always been
/// given them); `{}` when none is.
pub fn params_of(p: &JobParams) -> Value {
    let Ok(Value::Object(o)) = serde_json::to_value(p) else { return json!({}) };
    match o.into_iter().next() {
        Some((k, v)) if k == EXTENSION => ints(v),
        Some((_, v)) => v,
        None => json!({}),
    }
}

/// One kind's own message from a job's params ([`params_of`]): `params::<SpawnParams>(&cmd.params)`. One that isn't its
/// message is refused, naming it.
pub fn params<T: DeserializeOwned + MessageName>(standard: &Value) -> Result<T, String> {
    serde_json::from_value(standard.clone()).map_err(|e| format!("{}: {e}", T::NAME))
}

/// The same, never refused: one that isn't its message reads as an empty one. For a reader that has always skipped
/// what it can't read (node_ping's delay).
pub fn lenient<T: DeserializeOwned + MessageName + Default>(standard: &Value) -> T {
    serde_json::from_value(standard.clone()).unwrap_or_default()
}

/// One message from today's JSON, as /v1/node has it (core's answers there, a job's result), and the local socket and
/// extensions say it: `v1::<McpRecord>(&item)`. Strict about what's there, as the node's readers have been: a value of
/// the wrong type, or a word its enum hasn't got, is refused, naming the field (`mcp: "none" isn't one of board,
/// all`). Unknown fields are skipped; so is a list item of the wrong type.
pub fn v1<T: DeserializeOwned + MessageName>(today: &Value) -> Result<T, String> {
    let standard = standard_in(message(T::FULL_NAME), today, "", true)?;
    serde_json::from_value(standard).map_err(|e| format!("{}: {e}", T::NAME))
}

/// One kind's own message as today's JSON: a result to report, or params to send on.
pub fn value<T: Serialize + MessageName>(msg: &T) -> Value {
    today(message(T::FULL_NAME), serde_json::to_value(msg).unwrap_or_else(|_| json!({})))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::pointman::v1::*;

    /// Today's JSON without what's the same as leaving it out (nulls, empty lists and maps), whole numbers as ints.
    fn bare(v: &Value) -> Value {
        match v {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), bare(v)))
                    .filter(|(_, v)| !v.is_null() && v != &json!([]) && v != &json!({}))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(bare).collect()),
            v => ints(v.clone()),
        }
    }

    fn fixtures() -> Vec<(String, Value)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../proto/fixtures/jobs");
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
        assert_eq!(jobs.len(), 45);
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

    /// What the stream carries (each fixture's typed JobParams) is what a kind's reader takes: its member, read as its
    /// message; an extension's own kind is its Struct's object, whole numbers as integers.
    #[test]
    fn a_commands_params_are_its_kinds_member_on_the_wire() {
        for (kind, job) in fixtures() {
            let wire: JobParams = serde_json::from_value(job["typed"].clone()).unwrap();
            let member = params_of(&wire);
            let (k, want) = job["typed"].as_object().unwrap().iter().next().unwrap();
            assert_eq!(&member, want, "{kind}: {k}");
        }
        let wake: AgentWakeParams =
            params(&params_of(&params_pb("agent.wake", &fixture_params("agent.wake")).unwrap())).unwrap();
        assert_eq!(wake.run.id, "run_3301");
        let ext = params_pb("rota.status", &json!({"week": 43, "who": ["scene"]})).unwrap();
        assert_eq!(params_of(&ext), json!({"week": 43, "who": ["scene"]}));
        assert_eq!(params_of(&JobParams::default()), json!({}));
        // one that isn't its message is refused, naming it; lenient reads it as none
        let e = params::<SpawnParams>(&json!({"agent": 7})).unwrap_err();
        assert!(e.starts_with("SpawnParams: "), "{e}");
        assert_eq!(lenient::<NodePingParams>(&json!({"delayMs": 7})), NodePingParams::default());
        assert_eq!(lenient::<NodePingParams>(&json!({"delayMs": "1.500s"})).delay_ms.nanos, 500_000_000);
    }

    fn fixture_params(kind: &str) -> Value {
        fixtures().into_iter().find(|j| j.0 == kind).unwrap().1["params"].clone()
    }

    #[test]
    fn one_kinds_message_and_the_forms_today_has() {
        let wake: AgentWakeParams =
            v1(&fixtures().into_iter().find(|j| j.0 == "agent.wake").unwrap().1["params"]).unwrap();
        assert_eq!(
            (wake.run.id.as_str(), wake.channel.id.as_str(), wake.agent.name.as_str()),
            ("run_3301", "ch_18120", "scene")
        );
        assert_eq!(wake.session.how, Some(agent_wake_params::session::How::HOW_RESUME.into()));
        let seal = &wake.mcp_records[0].secrets;
        assert_eq!(seal["docs_token"].secret_version.id, "sec_77");
        assert!(seal["spare"].sealed.is_none(), "null: no seal here");
        let ping: NodePingParams = v1(&json!({"delay_ms": 1500})).unwrap();
        assert_eq!((ping.delay_ms.seconds, ping.delay_ms.nanos), (1, 500_000_000));
        assert_eq!(value(&ping), json!({"delay_ms": 1500}));
        let open: TerminalOpenParams =
            v1(&json!({"terminal": "term_8", "kind": "shell", "driver_until": 1792753860, "rows": 40})).unwrap();
        assert_eq!((open.driver_until.seconds, open.rows), (1_792_753_860, Some(40)));
        assert_eq!(
            value(&open),
            json!({"terminal": "term_8", "kind": "shell", "rows": 40, "driver_until": 1792753860})
        );
        // the node takes a secret's text too, and the apps' ids come as doubles; today's key by v1_key first (a
        // secret.reveal's `secret` is its version, `name` its vault item: TYPES-20)
        let reveal: SecretRevealParams = v1(&json!({"secret": "sec_9", "name": "openai_key"})).unwrap();
        assert_eq!((reveal.secret_version.id.as_str(), reveal.secret.name.as_str()), ("sec_9", "openai_key"));
        let publish: PublishParams = v1(&json!({"path": "a", "channel_id": 61.0})).unwrap();
        assert_eq!(publish.channel.id, "ch_61");
        assert_eq!(value(&publish), json!({"path": "a", "channel_id": 61}));
    }

    /// A kind's own reader refuses what isn't its type, naming the field, as the node's readers always have; a list's
    /// items of the wrong type are left out, as their `filter_map(as_str)` did.
    #[test]
    fn a_kinds_reader_names_what_isnt_its_type() {
        let refused = |p: Value| v1::<AgentWakeParams>(&p).unwrap_err();
        assert_eq!(refused(json!({"mcp": "none"})), r#"mcp: "none" isn't one of board, all"#);
        assert_eq!(
            refused(json!({"session": {"id": "x", "how": "fork"}})),
            r#"session.how: "fork" isn't one of new, resume"#
        );
        assert_eq!(refused(json!({"profile": ["loupe"]})), r#"profile: ["loupe"] isn't an id"#);
        assert_eq!(refused(json!({"notes": 4})), "notes: 4 isn't text");
        assert_eq!(refused(json!({"mcp_servers": "x"})), r#"mcp_servers: "x" isn't a list"#);
        assert_eq!(refused(json!({"channel": "five", "run_id": true})), r#"run_id: true isn't an id"#);
        let wake: AgentWakeParams = v1(&json!({"behaviors": ["karpathy", 3], "model": null, "colour": "red"})).unwrap();
        assert_eq!(wake.behaviors.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["karpathy"]);
        let open = |p: Value| v1::<TerminalOpenParams>(&p).unwrap_err();
        assert_eq!(open(json!({"driver_mode": "root"})), r#"driver_mode: "root" isn't one of read, type"#);
        assert_eq!(open(json!({"command": ["nvim"]})), r#"command: ["nvim"] isn't text"#);
        assert_eq!(open(json!({"cols": "wide"})), r#"cols: "wide" isn't a number"#);
        // reading a whole job is lenient: what isn't its type is left out, never the job refused
        let got = params_pb("agent.wake", &json!({"handle": "scene", "mcp": "none", "notes": 4})).unwrap();
        assert_eq!(params_value(&got), json!({"handle": "scene"}));
    }

    #[test]
    fn open_lists_skip_the_unknown() {
        // an extension's own kind is kept whole, never refused
        let got = params_pb("rota.status", &json!({"week": 43, "who": ["scene"]})).unwrap();
        assert!(matches!(got.kind, Some(__buffa::oneof::job_params::Kind::Extension(_))));
        assert_eq!(params_value(&got), json!({"week": 43, "who": ["scene"]}));
        assert!(!built_in("rota.status") && !built_in(EXTENSION));
        // a field or a word a later core may send is skipped
        let got =
            params_pb("terminal.drive", &json!({"terminal": "term_1", "op": "scroll", "lines": 5, "x": 1})).unwrap();
        assert_eq!(params_value(&got), json!({"terminal": "term_1", "lines": 5}));
        // a value of the wrong type isn't the kind's (a number is an agent's id now: mem_7)
        assert!(v1::<SpawnParams>(&json!({"handle": true})).is_err());
    }
}
