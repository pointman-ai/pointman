//! The node socket's lines as the generated messages (TYPES-10; proto/pointman/v1/node_socket.proto), in the shape
//! today's socket speaks: nothing on the wire changes before the switch (TYPES-12), where the socket takes standard
//! JSON and this goes.
//!
//! Protobuf's standard JSON is camelCase, leaves out a field at its default and writes a 64-bit number as text. The
//! socket's is the .proto names, with every field of an answer written and its 64-bit numbers as numbers. So a
//! message is written through its descriptor ([`answer`], [`request`]): each field in declaration order under its
//! own name; one at its default as itself (`false`, `0`, `""`, `[]`, `{}`), a field with presence (`optional`, a
//! message) only when set, and `null` when the caller says it has nothing (`nulls`). Read, a line is any of the
//! names ([`read`]). A field typed `Value`, `Struct` or `ListValue` is free-form and travels beside the message as
//! the line has it ([`Free`]): protobuf's `Value` holds every number as a double and loses a key's place.

use std::collections::BTreeMap;

use buffa::MessageName;
use buffa_descriptor::{FieldKind, MessageDescriptor, ScalarType, SingularKind};
use serde::de::DeserializeOwned;
use serde::ser::SerializeMap;
use serde::Serialize;
use serde_json::value::{to_raw_value, RawValue};
use serde_json::{Map, Value};

/// A generated message of the socket's.
pub trait Wired: MessageName + Serialize + DeserializeOwned {}
impl<M: MessageName + Serialize + DeserializeOwned> Wired for M {}

/// The free-form fields of a line, by their .proto names, each as the line has it.
#[derive(Default, Debug)]
pub struct Free(Vec<(String, Box<RawValue>)>);

impl Free {
    pub fn new() -> Free {
        Free::default()
    }

    pub fn with(mut self, name: &str, v: &Value) -> Free {
        self.0.push((name.to_string(), to_raw_value(v).expect("a value encodes")));
        self
    }

    pub fn with_raw(mut self, name: &str, raw: Box<RawValue>) -> Free {
        self.0.push((name.to_string(), raw));
        self
    }

    pub fn raw(&self, name: &str) -> Option<&RawValue> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, r)| r.as_ref())
    }

    /// As a value: None when the line didn't have it.
    pub fn value(&self, name: &str) -> Option<Value> {
        self.raw(name).and_then(|r| serde_json::from_str(r.get()).ok())
    }
}

/// A line: its fields in order, each as JSON text.
#[derive(Debug)]
pub struct Line(Vec<(String, Box<RawValue>)>);

impl Serialize for Line {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl Line {
    /// The line with `id` last, as the node answers.
    pub fn with_id(mut self, id: &RawValue) -> Line {
        self.0.retain(|(k, _)| k != "id");
        self.0.push(("id".into(), id.to_owned()));
        self
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a line encodes")
    }

    pub fn to_value(&self) -> Value {
        serde_json::from_str(&self.to_json()).expect("a line is JSON")
    }
}

fn pool_message<M: Wired>() -> &'static MessageDescriptor {
    crate::types::pool().message_by_name(M::FULL_NAME).unwrap_or_else(|| panic!("{} is in the descriptors", M::FULL_NAME))
}

/// Whether a field holds free-form JSON.
fn is_free(f: &buffa_descriptor::FieldDescriptor) -> bool {
    match f.kind() {
        FieldKind::Singular(SingularKind::Message(i)) => {
            matches!(
                crate::types::pool().message(i).full_name(),
                "google.protobuf.Value" | "google.protobuf.Struct" | "google.protobuf.ListValue"
            )
        }
        _ => false,
    }
}

/// The key the socket uses: the .proto name, or the JSON name where the .proto set one (`for`).
fn key(f: &buffa_descriptor::FieldDescriptor) -> String {
    let camel = {
        let mut out = String::new();
        let mut up = false;
        for c in f.name().chars() {
            if c == '_' {
                up = true;
            } else if up {
                out.extend(c.to_uppercase());
                up = false;
            } else {
                out.push(c);
            }
        }
        out
    };
    if f.json_name() == camel { f.name().to_string() } else { f.json_name().to_string() }
}

fn default_of(s: ScalarType) -> Value {
    match s {
        ScalarType::Bool => Value::Bool(false),
        ScalarType::String => Value::String(String::new()),
        ScalarType::Double | ScalarType::Float => serde_json::json!(0.0),
        _ => Value::from(0),
    }
}

/// Standard JSON's text for a 64-bit number, back to a number.
fn number(s: ScalarType, v: Value) -> Value {
    match (s, &v) {
        (ScalarType::Uint64 | ScalarType::Fixed64, Value::String(t)) => t.parse::<u64>().map(Value::from).unwrap_or(v),
        (ScalarType::Int64 | ScalarType::Sint64 | ScalarType::Sfixed64, Value::String(t)) => {
            t.parse::<i64>().map(Value::from).unwrap_or(v)
        }
        _ => v,
    }
}

fn single(kind: SingularKind, v: Value, nulls: &[&str], full: bool) -> Value {
    match (kind, v) {
        (SingularKind::Scalar(s), v) => number(s, v),
        (SingularKind::Message(i), Value::Object(o)) => {
            let d = crate::types::pool().message(i);
            if matches!(d.full_name(), "google.protobuf.Value" | "google.protobuf.Struct") {
                Value::Object(o)
            } else {
                Value::Object(object(d, o, nulls, full))
            }
        }
        (_, v) => v,
    }
}

/// level's (nested messages have none).
fn object(d: &MessageDescriptor, mut v: Map<String, Value>, nulls: &[&str], full: bool) -> Map<String, Value> {
    let mut out = Map::new();
    for f in d.fields() {
        let (name, standard) = (key(f), f.json_name());
        let got = v.remove(standard).or_else(|| v.remove(f.name()));
        let value = match (got, f.kind()) {
            (Some(Value::Null), _) | (None, _) if nulls.contains(&f.name()) => Some(Value::Null),
            (Some(got), FieldKind::Singular(k)) => Some(single(k, got, nulls, full)),
            (Some(Value::Array(a)), FieldKind::List(k)) => Some(Value::Array(a.into_iter().map(|e| single(k, e, nulls, full)).collect())),
            (Some(Value::Object(m)), FieldKind::Map { value: k, .. }) => {
                let sorted: BTreeMap<String, Value> = m.into_iter().map(|(k2, e)| (k2, single(k, e, nulls, full))).collect();
                Some(Value::Object(sorted.into_iter().collect()))
            }
            (Some(got), _) => Some(got),
            (None, FieldKind::List(_)) if full => Some(Value::Array(vec![])),
            (None, FieldKind::Map { .. }) if full => Some(Value::Object(Map::new())),
            (None, FieldKind::Singular(SingularKind::Scalar(s)))
                if full && f.presence() == buffa::editions::FieldPresence::Implicit =>
            {
                Some(default_of(s))
            }
            (None, _) => None,
        };
        if let Some(value) = value {
            out.insert(name, value);
        }
    }
    out
}

fn written<M: Wired>(msg: &M, nulls: &[&str], free: Free, head: Vec<(String, Box<RawValue>)>, full: bool) -> Line {
    let d = pool_message::<M>();
    let Value::Object(v) = serde_json::to_value(msg).expect("a message encodes") else { panic!("a message is an object") };
    let body = object(d, v, nulls, full);
    let mut out = head;
    let mut free = free.0;
    for f in d.fields() {
        let name = key(f);
        if is_free(f) {
            if let Some(i) = free.iter().position(|(n, _)| n == f.name()) {
                out.push((name, free.remove(i).1));
            } else if nulls.contains(&f.name()) {
                out.push((name, to_raw_value(&Value::Null).expect("null encodes")));
            }
        } else if let Some(v) = body.get(&name) {
            out.push((name, to_raw_value(v).expect("a value encodes")));
        }
    }
    Line(out)
}

/// An answer: every field written, those in `nulls` as `null` when unset. The caller adds the `id`.
pub fn answer<M: Wired>(msg: &M, nulls: &[&str], free: Free) -> Line {
    written(msg, nulls, free, vec![], true)
}

/// A request line: `{id?, op, …}`, a field left out when it's unset or empty.
pub fn request<M: Wired>(op: &str, id: Option<&Value>, msg: &M, free: Free) -> Line {
    let mut head = vec![];
    if let Some(id) = id {
        head.push(("id".to_string(), to_raw_value(id).expect("an id encodes")));
    }
    head.push(("op".to_string(), to_raw_value(op).expect("a name encodes")));
    written(msg, &[], free, head, false)
}

/// A line read: the message, and the free-form fields beside it. A key it doesn't know is left out.
pub fn read<M: Wired>(line: &str) -> Result<(M, Free), String> {
    let d = pool_message::<M>();
    let all: Vec<(String, Box<RawValue>)> = {
        struct Pairs(Vec<(String, Box<RawValue>)>);
        impl<'de> serde::Deserialize<'de> for Pairs {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Pairs, D::Error> {
                struct V;
                impl<'de> serde::de::Visitor<'de> for V {
                    type Value = Pairs;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        f.write_str("an object")
                    }
                    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> Result<Pairs, A::Error> {
                        let mut out = vec![];
                        while let Some(kv) = m.next_entry::<String, Box<RawValue>>()? {
                            out.push(kv);
                        }
                        Ok(Pairs(out))
                    }
                }
                d.deserialize_map(V)
            }
        }
        serde_json::from_str::<Pairs>(line).map_err(|e| e.to_string())?.0
    };
    let mut free = Free::new();
    let mut rest = Map::new();
    for (k, raw) in all {
        let freed = d.fields().iter().find(|f| (f.name() == k || f.json_name() == k || key(f) == k) && is_free(f));
        match freed {
            Some(f) => free = free.with_raw(f.name(), raw),
            None => {
                rest.insert(k, serde_json::from_str(raw.get()).map_err(|e| e.to_string())?);
            }
        }
    }
    let msg = serde_json::from_value::<M>(Value::Object(rest)).map_err(|e| e.to_string())?;
    Ok((msg, free))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::types::pointman::v1::*;

    fn text(line: Line) -> String {
        line.to_json()
    }

    #[test]
    fn an_answer_writes_every_field_in_order_under_the_proto_names() {
        let a = SocketAgentMoveCancelAnswer { ok: true, state: "none".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[], Free::new())), r#"{"ok":true,"cancelled":false,"state":"none"}"#);
        let a = SocketAgentRestartStatusAnswer { ok: true, build: "abc".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[], Free::new())), r#"{"ok":true,"build":"abc","restarts":[]}"#);
    }

    #[test]
    fn a_field_with_presence_is_left_out_unless_the_caller_says_null() {
        let a = SocketSessionStatusAnswer { ok: true, state: "missing".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[], Free::new())), r#"{"ok":true,"state":"missing"}"#);
        assert_eq!(text(answer(&a, &["pane"], Free::new())), r#"{"ok":true,"pane":null,"state":"missing"}"#);
        let a = SocketSessionStatusAnswer { ok: true, pane: Some("p1".into()), state: "idle".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &["pane"], Free::new())), r#"{"ok":true,"pane":"p1","state":"idle"}"#);
    }

    #[test]
    fn a_free_form_field_keeps_its_numbers_and_key_order() {
        let a = SocketPersonCallAnswer { status: Some(200), ..Default::default() };
        let body = r#"{"z":1,"a":5,"big":18446744073709551615,"f":1.50}"#;
        let free = Free::new().with_raw("body", RawValue::from_string(body.to_string()).unwrap());
        assert_eq!(text(answer(&a, &[], free)), format!(r#"{{"status":200,"body":{body}}}"#));
    }

    #[test]
    fn a_64_bit_number_is_a_number_on_the_socket_both_ways() {
        let r = SocketHookReport {
            event: "Stop".into(),
            session_id: "s1".into(),
            seq: 1_761_000_000_123_456_789,
            pid: Some(77),
            ..Default::default()
        };
        let line = request("session.report", Some(&json!(1)), &SocketSessionReportRequest { report: Some(r.clone()).into(), ..Default::default() }, Free::new());
        assert_eq!(
            text(line),
            r#"{"id":1,"op":"session.report","report":{"event":"Stop","session_id":"s1","seq":1761000000123456789,"pid":77}}"#
        );
        let (got, _) = read::<SocketSessionReportRequest>(
            r#"{"id":1,"op":"session.report","report":{"event":"Stop","session_id":"s1","seq":1761000000123456789,"pid":77}}"#,
        )
        .unwrap();
        assert_eq!(got.report.as_option(), Some(&r));
    }

    #[test]
    fn a_line_is_read_by_either_name_and_ignores_what_it_doesnt_know() {
        let (r, free) = read::<SocketAgentMoveRequest>(
            r#"{"id":3,"op":"agent.move","handle":"a","session_id":"c","mcp_servers":null,"mcp_records":[{"n":1}],"extra":true}"#,
        )
        .unwrap();
        assert_eq!((r.handle.as_str(), r.session_id.as_deref(), r.mcp_servers.len()), ("a", Some("c"), 0));
        assert_eq!(free.value("mcp_records"), Some(json!([{"n": 1}])));
    }

    #[test]
    fn a_name_the_proto_renames_is_written_as_the_socket_has_it() {
        let p = SocketHealthPart { id: "node".into(), kind: "node".into(), name: "n".into(), state: "ok".into(), ..Default::default() };
        let got = text(answer(&p, &["parent", "version", "latest", "why", "used_for"], Free::new()));
        assert_eq!(
            got,
            r#"{"id":"node","kind":"node","parent":null,"name":"n","version":null,"latest":null,"state":"ok","needs":[],"why":null,"for":null}"#
        );
    }

    #[test]
    fn every_op_and_line_is_in_the_descriptors() {
        for name in [
            "SocketNodeHealthAnswer", "SocketNodeExtensionsAnswer", "SocketNodeFixRequest", "SocketNodeFixAnswer",
            "SocketNodeGcRequest", "SocketNodeGcAnswer", "SocketSessionListAnswer", "SocketSessionStartRequest",
            "SocketSessionStartAnswer", "SocketSessionStatusAnswer", "SocketSessionPromptRequest",
            "SocketSessionPromptAnswer", "SocketSessionStopAnswer", "SocketSessionReportRequest",
            "SocketSessionReportAnswer", "SocketAgentMoveRequest", "SocketAgentMoveInNodeAnswer",
            "SocketAgentMoveCheckAnswer", "SocketAgentMoveStatusAnswer", "SocketAgentMoveCancelAnswer",
            "SocketAgentRestartRequest", "SocketAgentRestartCancelRequest", "SocketAgentRestartAnswer",
            "SocketAgentRestartStatusAnswer", "SocketAgentRestartCancelAnswer", "SocketExtCallRequest",
            "SocketExtCallAnswer", "SocketExtWaitRequest", "SocketExtWaitAnswer", "SocketPersonAskRequest",
            "SocketPersonAskAnswer", "SocketPersonCallRequest", "SocketPersonCallAnswer", "SocketCallRequest",
            "SocketCallAnswer", "SocketUpdateRequest", "SocketFailure", "SocketEmptyRequest", "SocketHandleRequest",
        ] {
            let full = format!("pointman.v1.{name}");
            assert!(crate::types::pool().message_by_name(&full).is_some(), "{full}");
        }
    }
}
