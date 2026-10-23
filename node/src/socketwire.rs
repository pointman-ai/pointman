//! The node socket's lines as the generated messages (TYPES-10; proto/pointman/node/v1/node_socket.proto), in the
//! shape today's socket speaks: nothing on the wire changes before the switch (TYPES-12), where the socket takes
//! standard JSON and this goes.
//!
//! Protobuf's standard JSON is camelCase, leaves out a field at its default and writes a 64-bit number as text. The
//! socket's is the .proto names, with every field of an answer written and its 64-bit numbers as numbers. So a
//! message is written through its descriptor ([`answer`], [`request`]): each field in declaration order under its
//! own name; one at its default as itself (`false`, `0`, `""`, `[]`, `{}`), a field with presence (`optional`, a
//! message) only when set, and `null` when the caller says it has nothing (`nulls`). Read, a line is any of the
//! names ([`read`]). A `Value`, `Struct` or `ListValue` holds every number as a double: written, a whole number
//! within 2^53 is an integer (`5`, not `5.0`, the same value to every reader), and its keys are in order.

use buffa::MessageName;
use buffa_descriptor::{FieldKind, MessageDescriptor, ScalarType, SingularKind};
use buffa_types::google::protobuf::{ListValue, Struct, Value as PbValue};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

/// A generated message of the socket's.
pub trait Wired: MessageName + Serialize + DeserializeOwned {}
impl<M: MessageName + Serialize + DeserializeOwned> Wired for M {}

/// A line: its fields in order.
#[derive(Debug, Clone, PartialEq)]
pub struct Line(Map<String, Value>);

impl Line {
    /// The line with `id` last, as the node answers.
    pub fn with_id(mut self, id: Value) -> Line {
        self.0.shift_remove("id");
        self.0.insert("id".into(), id);
        self
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.0).expect("a line encodes")
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.0.clone())
    }
}

/// A free-form field's JSON, as the socket writes it: a whole number within 2^53 is an integer, an object's keys
/// are in order.
fn plain(v: Value) -> Value {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() <= EXACT => Value::from(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(plain).collect()),
        Value::Object(o) => {
            let sorted: std::collections::BTreeMap<String, Value> = o.into_iter().map(|(k, v)| (k, plain(v))).collect();
            Value::Object(sorted.into_iter().collect())
        }
        other => other,
    }
}

/// A `Value` as JSON.
pub fn json_of(v: &PbValue) -> Value {
    plain(serde_json::to_value(v).expect("a value encodes"))
}

/// A `ListValue` as a JSON array.
pub fn list_json(v: &ListValue) -> Value {
    plain(serde_json::to_value(v).expect("a list encodes"))
}

/// A `Struct` as a JSON object.
pub fn struct_json(v: &Struct) -> Value {
    plain(serde_json::to_value(v).expect("a struct encodes"))
}

/// JSON as a `Value`.
pub fn pb_value(v: &Value) -> PbValue {
    serde_json::from_value(v.clone()).expect("any JSON is a value")
}

/// A JSON array as a `ListValue` (an empty one for anything else).
pub fn pb_list(v: &Value) -> ListValue {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// A JSON object as a `Struct` (an empty one for anything else).
pub fn pb_struct(v: &Value) -> Struct {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

fn pool_message<M: Wired>() -> &'static MessageDescriptor {
    crate::types::pool().message_by_name(M::FULL_NAME).unwrap_or_else(|| panic!("{} is in the descriptors", M::FULL_NAME))
}

/// Whether a message is free-form JSON.
fn free_form(name: &str) -> bool {
    matches!(name, "google.protobuf.Value" | "google.protobuf.Struct" | "google.protobuf.ListValue")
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
    match kind {
        SingularKind::Scalar(s) => number(s, v),
        SingularKind::Message(i) => {
            let d = crate::types::pool().message(i);
            match v {
                v if free_form(d.full_name()) => plain(v),
                Value::Object(o) => Value::Object(object(d, o, nulls, full)),
                v => v,
            }
        }
        _ => v,
    }
}

/// A message's JSON object in the socket's shape. `full` writes a field at its default.
fn object(d: &MessageDescriptor, mut v: Map<String, Value>, nulls: &[&str], full: bool) -> Map<String, Value> {
    let mut out = Map::new();
    for f in d.fields() {
        let (name, standard) = (key(f), f.json_name());
        let got = v.shift_remove(standard).or_else(|| v.shift_remove(f.name()));
        let value = match (got, f.kind()) {
            (Some(Value::Null), _) | (None, _) if nulls.contains(&f.name()) => Some(Value::Null),
            (Some(got), FieldKind::Singular(k)) => Some(single(k, got, nulls, full)),
            (Some(Value::Array(a)), FieldKind::List(k)) => {
                Some(Value::Array(a.into_iter().map(|e| single(k, e, nulls, full)).collect()))
            }
            (Some(Value::Object(m)), FieldKind::Map { value: k, .. }) => {
                let sorted: std::collections::BTreeMap<String, Value> =
                    m.into_iter().map(|(k2, e)| (k2, single(k, e, nulls, full))).collect();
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

fn written<M: Wired>(msg: &M, nulls: &[&str], head: Map<String, Value>, full: bool) -> Line {
    let d = pool_message::<M>();
    let Value::Object(v) = serde_json::to_value(msg).expect("a message encodes") else { panic!("a message is an object") };
    let mut out = head;
    out.extend(object(d, v, nulls, full));
    Line(out)
}

/// An answer: every field written, those in `nulls` as `null` when unset. The caller adds the `id`.
pub fn answer<M: Wired>(msg: &M, nulls: &[&str]) -> Line {
    written(msg, nulls, Map::new(), true)
}

/// A request line: `{id?, op?, …}` (a call line has no op), a field left out when it's unset or empty.
pub fn request<M: Wired>(op: Option<&str>, id: Option<&Value>, msg: &M) -> Line {
    let mut head = Map::new();
    if let Some(id) = id {
        head.insert("id".into(), id.clone());
    }
    if let Some(op) = op {
        head.insert("op".into(), Value::from(op));
    }
    written(msg, &[], head, false)
}

/// A line read. A key it doesn't know is left out; a name may be the .proto's or protobuf JSON's.
pub fn read<M: Wired>(line: &str) -> Result<M, String> {
    serde_json::from_str::<M>(line).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::types::pointman::node::v1::*;

    fn text(line: Line) -> String {
        line.to_json()
    }

    #[test]
    fn an_answer_writes_every_field_in_order_under_the_proto_names() {
        let a = SocketAgentMoveCancelAnswer { ok: true, state: "none".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"cancelled":false,"state":"none"}"#);
        let a = SocketAgentRestartStatusAnswer { ok: true, build: "abc".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"build":"abc","restarts":[]}"#);
    }

    #[test]
    fn a_field_with_presence_is_left_out_unless_the_caller_says_null() {
        let a = SocketSessionStatusAnswer { ok: true, state: "missing".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"state":"missing"}"#);
        assert_eq!(text(answer(&a, &["pane"])), r#"{"ok":true,"pane":null,"state":"missing"}"#);
        let a = SocketSessionStatusAnswer { ok: true, pane: Some("p1".into()), state: "idle".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &["pane"])), r#"{"ok":true,"pane":"p1","state":"idle"}"#);
    }

    #[test]
    fn a_free_form_field_writes_whole_numbers_as_integers_and_keeps_its_values() {
        let body = json!({"z": 1, "a": 5, "f": 1.5, "n": null, "list": [1, "x", true, 2.0], "big": 9007199254740992u64});
        let a = SocketPersonCallAnswer { status: Some(200), body: Some(pb_value(&body)).into(), ..Default::default() };
        assert_eq!(
            text(answer(&a, &[])),
            r#"{"status":200,"body":{"a":5,"big":9007199254740992,"f":1.5,"list":[1,"x",true,2],"n":null,"z":1}}"#
        );
        // read back, the same value
        let got = read::<SocketPersonCallAnswer>(&text(answer(&a, &[]))).unwrap();
        assert_eq!(json_of(got.body.as_option().unwrap()), json!({"a":5,"big":9007199254740992u64,"f":1.5,"list":[1,"x",true,2],"n":null,"z":1}));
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
        let line = request(
            Some("session.report"),
            Some(&json!(1)),
            &SocketSessionReportRequest { report: Some(r.clone()).into(), ..Default::default() },
        );
        let sent = r#"{"id":1,"op":"session.report","report":{"event":"Stop","session_id":"s1","seq":1761000000123456789,"pid":77}}"#;
        assert_eq!(text(line), sent);
        let got = read::<SocketSessionReportRequest>(sent).unwrap();
        assert_eq!(got.report.as_option(), Some(&r));
    }

    #[test]
    fn a_line_is_read_by_either_name_and_ignores_what_it_doesnt_know() {
        let r = read::<SocketAgentMoveRequest>(
            r#"{"id":3,"op":"agent.move","handle":"a","session_id":"c","mcp_servers":null,"mcp_records":[{"n":1}],"extra":true}"#,
        )
        .unwrap();
        assert_eq!((r.handle.as_str(), r.session_id.as_deref(), r.mcp_servers.len()), ("a", Some("c"), 0));
        assert_eq!(list_json(r.mcp_records.as_option().unwrap()), json!([{"n": 1}]));
        let r = read::<SocketAgentMoveRequest>(r#"{"handle":"a","sessionId":"d"}"#).unwrap();
        assert_eq!(r.session_id.as_deref(), Some("d"));
    }

    #[test]
    fn a_name_the_proto_renames_is_written_as_the_socket_has_it() {
        let p = SocketHealthPart { id: "node".into(), kind: "node".into(), name: "n".into(), state: "ok".into(), ..Default::default() };
        let got = text(answer(&p, &["parent", "version", "latest", "why", "used_for"]));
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
            let full = format!("pointman.node.v1.{name}");
            assert!(crate::types::pool().message_by_name(&full).is_some(), "{full}");
        }
    }
}
