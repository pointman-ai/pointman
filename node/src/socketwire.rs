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
use crate::types::pointman::node::v1::{SocketExtensionList, SocketKindList, SocketOfferChange, SocketUpdateBody};
use serde_json::value::{to_raw_value, RawValue};
use serde_json::{Map, Value};

/// The fields that hold JSON text the node only forwards (an MCP request, core's answer): `string`s in the message,
/// the JSON they hold on today's socket, byte for byte.
const RAW: [(&str, &str); 4] = [
    ("pointman.node.v1.SocketCallRequest", "body"),
    ("pointman.node.v1.SocketCallAnswer", "body"),
    ("pointman.node.v1.SocketPersonCallRequest", "body"),
    ("pointman.node.v1.SocketPersonCallAnswer", "body"),
];

fn raw_fields(message: &str) -> impl Iterator<Item = &'static str> + '_ {
    RAW.iter().filter(move |(m, _)| *m == message).map(|(_, f)| *f)
}

/// A generated message of the socket's.
pub trait Wired: MessageName + Serialize + DeserializeOwned {}
impl<M: MessageName + Serialize + DeserializeOwned> Wired for M {}

/// A line: its fields in order.
#[derive(Debug, Clone)]
pub struct Line(Vec<(String, Box<RawValue>)>);

impl PartialEq for Line {
    fn eq(&self, other: &Line) -> bool {
        self.to_json() == other.to_json()
    }
}

impl Serialize for Line {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl Line {
    /// The line with `id` last, as the node answers.
    pub fn with_id(mut self, id: Value) -> Line {
        self.0.retain(|(k, _)| k != "id");
        self.0.push(("id".into(), to_raw_value(&id).expect("an id encodes")));
        self
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a line encodes")
    }

    pub fn to_value(&self) -> Value {
        serde_json::from_str(&self.to_json()).expect("a line is JSON")
    }

    /// A field's JSON text, as written.
    pub fn raw(&self, name: &str) -> Option<&RawValue> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_ref())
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
    crate::types::pool()
        .message_by_name(M::FULL_NAME)
        .unwrap_or_else(|| panic!("{} is in the descriptors", M::FULL_NAME))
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
    if f.json_name() == camel {
        f.name().to_string()
    } else {
        f.json_name().to_string()
    }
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

fn single(kind: SingularKind, v: Value, nulls: &[&str], keep: &[&str], full: bool) -> Value {
    match kind {
        SingularKind::Scalar(s) => number(s, v),
        SingularKind::Message(i) => {
            let d = crate::types::pool().message(i);
            match v {
                v if free_form(d.full_name()) => plain(v),
                Value::Object(o) => Value::Object(object(d, o, nulls, keep, full)),
                v => v,
            }
        }
        _ => v,
    }
}

/// A message's JSON object in the socket's shape. `full` writes a field at its default.
fn object(
    d: &MessageDescriptor,
    mut v: Map<String, Value>,
    nulls: &[&str],
    keep: &[&str],
    full: bool,
) -> Map<String, Value> {
    let mut out = Map::new();
    for f in d.fields() {
        let (name, standard) = (key(f), f.json_name());
        let got = v.shift_remove(standard).or_else(|| v.shift_remove(f.name()));
        let value = match (got, f.kind()) {
            (Some(Value::Null), _) | (None, _) if nulls.contains(&f.name()) => Some(Value::Null),
            (Some(got), FieldKind::Singular(k)) => Some(single(k, got, nulls, keep, full)),
            (Some(Value::Array(a)), FieldKind::List(k)) => {
                Some(Value::Array(a.into_iter().map(|e| single(k, e, nulls, keep, full)).collect()))
            }
            (Some(Value::Object(m)), FieldKind::Map { value: k, .. }) => {
                let sorted: std::collections::BTreeMap<String, Value> =
                    m.into_iter().map(|(k2, e)| (k2, single(k, e, nulls, keep, full))).collect();
                Some(Value::Object(sorted.into_iter().collect()))
            }
            (Some(got), _) => Some(got),
            (None, FieldKind::List(_)) if full || keep.contains(&f.name()) => Some(Value::Array(vec![])),
            (None, FieldKind::Map { .. }) if full || keep.contains(&f.name()) => Some(Value::Object(Map::new())),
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

fn written<M: Wired>(msg: &M, nulls: &[&str], keep: &[&str], head: Map<String, Value>, full: bool) -> Line {
    let d = pool_message::<M>();
    let Value::Object(v) = serde_json::to_value(msg).expect("a message encodes") else {
        panic!("a message is an object")
    };
    let mut fields: Vec<(String, Box<RawValue>)> =
        head.into_iter().map(|(k, v)| (k, to_raw_value(&v).expect("a value encodes"))).collect();
    let raw: Vec<&str> = raw_fields(M::FULL_NAME).collect();
    for (k, v) in object(d, v, nulls, keep, full) {
        let text = match (&v, raw.contains(&k.as_str())) {
            (Value::String(t), true) => RawValue::from_string(t.clone()).ok(),
            _ => None,
        };
        fields.push((k, text.unwrap_or_else(|| to_raw_value(&v).expect("a value encodes"))));
    }
    Line(fields)
}

/// An answer: every field written, those in `nulls` as `null` when unset. The caller adds the `id`.
pub fn answer<M: Wired>(msg: &M, nulls: &[&str]) -> Line {
    written(msg, nulls, &[], Map::new(), true)
}

/// A request line: `{id?, op?, …}` (a call line has no op), a field left out when it's unset or empty.
pub fn request<M: Wired>(op: Option<&str>, id: Option<&Value>, msg: &M) -> Line {
    request_keeping(op, id, msg, &[])
}

/// [`request`], writing the lists and maps named in `keep` even when they're empty.
pub fn request_keeping<M: Wired>(op: Option<&str>, id: Option<&Value>, msg: &M, keep: &[&str]) -> Line {
    let mut head = Map::new();
    if let Some(id) = id {
        head.insert("id".into(), id.clone());
    }
    if let Some(op) = op {
        head.insert("op".into(), Value::from(op));
    }
    written(msg, &[], keep, head, false)
}

/// An update line: `{id, update: {kinds?, extensions?}}`, a part left out when the change leaves it.
pub fn update_request(id: &Value, change: &SocketOfferChange) -> Line {
    let mut update = Map::new();
    if let Some(k) = change.kinds.as_option() {
        update.insert("kinds".into(), k.kinds.clone().into());
    }
    if let Some(e) = change.extensions.as_option() {
        update.insert("extensions".into(), crate::frames::extensions_out(&e.extensions).into());
    }
    let mut line = Map::new();
    line.insert("id".into(), id.clone());
    line.insert("update".into(), Value::Object(update));
    Line(line.into_iter().map(|(k, v)| (k, to_raw_value(&v).expect("a value encodes"))).collect())
}

/// An update line read: its id and the change. None when it isn't one.
pub fn read_update(line: &str) -> Result<(Value, SocketOfferChange), String> {
    let v: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let id = v.get("id").cloned().unwrap_or_default();
    let u = v.get("update").and_then(Value::as_object).ok_or("no update")?;
    let offer = crate::frames::offer_of(&Value::Object(u.clone())).ok_or("an update that isn't an offer")?;
    let mut change = SocketOfferChange::default();
    if u.get("kinds").is_some_and(|k| !k.is_null()) {
        change.kinds = Some(SocketKindList { kinds: offer.kinds, ..Default::default() }).into();
    }
    if u.get("extensions").is_some_and(|k| !k.is_null()) {
        change.extensions = Some(SocketExtensionList { extensions: offer.extensions, ..Default::default() }).into();
    }
    Ok((id, change))
}

/// What an update answers with, as the JSON text of the call line's `body`.
pub fn update_body(b: &SocketUpdateBody) -> String {
    serde_json::json!({"kinds": b.kinds, "extensions": crate::frames::extensions_out(&b.extensions), "sent": b.sent})
        .to_string()
}

/// A line read. A key it doesn't know is left out, and so is an enum value it doesn't know (types.md's rule 4,
/// TYPES-22); a name may be the .proto's or protobuf JSON's.
pub fn read<M: Wired>(line: &str) -> Result<M, String> {
    let open = buffa::json::JsonParseOptions::new().ignore_unknown_enum_values(true);
    buffa::json::with_json_parse_options(&open, || read_fields(line))
}

fn read_fields<M: Wired>(line: &str) -> Result<M, String> {
    let raw: Vec<&str> = raw_fields(M::FULL_NAME).collect();
    if raw.is_empty() {
        return serde_json::from_str::<M>(line).map_err(|e| e.to_string());
    }
    // a forwarded body is kept as the text it was
    let all: std::collections::BTreeMap<String, Box<RawValue>> = serde_json::from_str(line).map_err(|e| e.to_string())?;
    let mut fields = Map::new();
    for (k, v) in all {
        let value = if raw.contains(&k.as_str()) && v.get() != "null" {
            Value::String(v.get().to_string())
        } else {
            serde_json::from_str(v.get()).map_err(|e| e.to_string())?
        };
        fields.insert(k, value);
    }
    serde_json::from_value::<M>(Value::Object(fields)).map_err(|e| e.to_string())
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
        let a =
            SocketSessionStatusAnswer { ok: true, pane: Some("p1".into()), state: "idle".into(), ..Default::default() };
        assert_eq!(text(answer(&a, &["pane"])), r#"{"ok":true,"pane":"p1","state":"idle"}"#);
    }

    #[test]
    fn a_free_form_field_writes_whole_numbers_as_integers_and_keeps_its_values() {
        let body =
            json!({"z": 1, "a": 5, "f": 1.5, "n": null, "list": [1, "x", true, 2.0], "big": 9007199254740992u64});
        let a = SocketExtCallAnswer { ok: true, result: Some(pb_value(&body)).into(), ..Default::default() };
        assert_eq!(
            text(answer(&a, &[])),
            r#"{"ok":true,"result":{"a":5,"big":9007199254740992,"f":1.5,"list":[1,"x",true,2],"n":null,"z":1}}"#
        );
        // read back, the same value
        let got = read::<SocketExtCallAnswer>(&text(answer(&a, &[]))).unwrap();
        assert_eq!(
            json_of(got.result.as_option().unwrap()),
            json!({"a":5,"big":9007199254740992u64,"f":1.5,"list":[1,"x",true,2],"n":null,"z":1})
        );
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
            r#"{"id":3,"op":"agent.move","agent":{"name":"a"},"session_id":"c","mcp_servers":null,"mcp_records":[{"n":1}],"extra":true}"#,
        )
        .unwrap();
        assert_eq!((r.agent.name.as_str(), r.session_id.as_deref(), r.mcp_servers.len()), ("a", Some("c"), 0));
        assert_eq!(list_json(r.mcp_records.as_option().unwrap()), json!([{"n": 1}]));
        let r = read::<SocketAgentMoveRequest>(r#"{"agent":{"name":"a"},"sessionId":"d"}"#).unwrap();
        assert_eq!(r.session_id.as_deref(), Some("d"));
    }

    #[test]
    fn an_enum_value_it_doesnt_know_is_skipped_and_the_rest_kept() {
        // no socket message has an enum yet: one from the extension protocol stands in (TYPES-22)
        use crate::types::pointman::extension::v1::OutputRequest;
        let r = read::<OutputRequest>(r#"{"path":"a.png","kind":"image","role":"ROLE_FROM_LATER","added_later":1}"#)
            .unwrap();
        assert_eq!((r.path.as_str(), r.kind.as_str(), r.role.to_i32()), ("a.png", "image", 0));
    }

    #[test]
    fn a_name_the_proto_renames_is_written_as_the_socket_has_it() {
        let p = SocketHealthPart {
            id: "node".into(),
            kind: "node".into(),
            name: "n".into(),
            state: "ok".into(),
            ..Default::default()
        };
        let got = text(answer(&p, &["parent", "version", "latest", "why", "used_for"]));
        assert_eq!(
            got,
            r#"{"id":"node","kind":"node","parent":null,"name":"n","version":null,"latest":null,"state":"ok","needs":[],"why":null,"for":null}"#
        );
    }

    #[test]
    fn every_op_and_line_is_in_the_descriptors() {
        for name in [
            "SocketNodeHealthAnswer",
            "SocketNodeExtensionsAnswer",
            "SocketNodeFixRequest",
            "SocketNodeFixAnswer",
            "SocketNodeGcRequest",
            "SocketNodeGcAnswer",
            "SocketSessionListAnswer",
            "SocketSessionStartRequest",
            "SocketSessionStartAnswer",
            "SocketSessionStatusAnswer",
            "SocketSessionPromptRequest",
            "SocketSessionPromptAnswer",
            "SocketSessionStopAnswer",
            "SocketSessionReportRequest",
            "SocketSessionReportAnswer",
            "SocketAgentMoveRequest",
            "SocketAgentMoveInNodeAnswer",
            "SocketAgentMoveCheckAnswer",
            "SocketAgentMoveStatusAnswer",
            "SocketAgentMoveCancelAnswer",
            "SocketAgentRestartRequest",
            "SocketAgentRestartCancelRequest",
            "SocketAgentRestartAnswer",
            "SocketAgentRestartStatusAnswer",
            "SocketAgentRestartCancelAnswer",
            "SocketExtCallRequest",
            "SocketExtCallAnswer",
            "SocketExtWaitRequest",
            "SocketExtWaitAnswer",
            "SocketPersonAskRequest",
            "SocketPersonAskAnswer",
            "SocketPersonCallRequest",
            "SocketPersonCallAnswer",
            "SocketCallRequest",
            "SocketCallAnswer",
            "SocketUpdateRequest",
            "SocketFailure",
            "SocketEmptyRequest",
            "SocketHandleRequest",
        ] {
            let full = format!("pointman.node.v1.{name}");
            assert!(crate::types::pool().message_by_name(&full).is_some(), "{full}");
        }
    }

    // ------------------------------------------------------------------------------------------------------------
    // The 21 ops and 2 lines as today's socket sends them, byte for byte (what the `json!` they replaced wrote).

    type Field<T> = buffa::MessageField<T, buffa::Inline<T>>;

    /// An agent as an answer names it: both halves (TYPES-20; ids as core gives them).
    fn agent(handle: &str) -> Field<crate::types::pointman::v1::MemberRef> {
        let id = match handle {
            "scene" => "mem_3",
            "loupe" => "mem_7",
            _ => "mem_9",
        };
        crate::types::pointman::v1::MemberRef { id: id.into(), name: handle.into(), ..Default::default() }.into()
    }

    /// An agent as the CLI asks for one: by its handle.
    fn by_name(handle: &str) -> Field<crate::types::pointman::v1::MemberRef> {
        crate::types::pointman::v1::MemberRef { name: handle.into(), ..Default::default() }.into()
    }

    /// A machine as an answer names it: both halves.
    fn machine(name: &str) -> Field<crate::types::pointman::v1::MachineRef> {
        crate::types::pointman::v1::MachineRef { id: "machine_2".into(), name: name.into(), ..Default::default() }.into()
    }

    fn s(v: &str) -> String {
        v.to_string()
    }

    #[test]
    fn node_ops_answer_as_they_did() {
        // node.health
        let part = SocketHealthPart {
            id: s("node/sessions"),
            kind: s("node"),
            parent: Some(s("node")),
            name: s("resident sessions"),
            state: s("ok"),
            why: Some(s("2 open")),
            ..Default::default()
        };
        let a = SocketNodeHealthAnswer { ok: true, parts: vec![part], ..Default::default() };
        assert_eq!(
            text(answer(&a, &crate::health::PART_NULLS)),
            r#"{"ok":true,"parts":[{"id":"node/sessions","kind":"node","parent":"node","name":"resident sessions","version":null,"latest":null,"state":"ok","needs":[],"why":"2 open","for":null}]}"#
        );
        // an extension's part, with what core wants of it
        let ext = SocketHealthPart {
            id: s("extension/rota"),
            kind: s("extension"),
            name: s("rota"),
            version: Some(s("0.5.1")),
            state: s("failing"),
            needs: vec![s("restart")],
            want: Some(s("0.6.0")),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&ext, &crate::health::PART_NULLS)),
            r#"{"id":"extension/rota","kind":"extension","parent":null,"name":"rota","version":"0.5.1","latest":null,"state":"failing","needs":["restart"],"why":null,"for":null,"want":"0.6.0"}"#
        );
        // node.extensions
        let a = SocketNodeExtensionsAnswer {
            extensions: Some(pb_list(&json!([{"id": "rota", "events": 2}]))).into(),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &[])), r#"{"extensions":[{"events":2,"id":"rota"}]}"#);
        let a = SocketNodeExtensionsAnswer { extensions: Some(pb_list(&json!([]))).into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"extensions":[]}"#);
        // node.fix
        let a =
            SocketNodeFixAnswer { ok: true, message: s("studio's pointman-node is restarting"), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"message":"studio's pointman-node is restarting"}"#);
        let a =
            SocketNodeFixAnswer { ok: true, message: s("Open it"), url: Some(s("https://x")), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"message":"Open it","url":"https://x"}"#);
        let a = SocketNodeFixAnswer { ok: true, message: s("signed in"), signed_in: Some(true), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"message":"signed in","signed_in":true}"#);
        // a failure, with and without a code
        let f = SocketFailure { error: s("nothing to restart for node/sessions"), ..Default::default() };
        assert_eq!(
            text(answer(&f, &[]).with_id(json!(14))),
            r#"{"error":"nothing to restart for node/sessions","id":14}"#
        );
        let f =
            SocketFailure { error: s("no extension x runs here"), code: Some(s("not_found")), ..Default::default() };
        assert_eq!(text(answer(&f, &[])), r#"{"error":"no extension x runs here","code":"not_found"}"#);
    }

    #[test]
    fn node_gc_answers_as_it_did() {
        let plan = vec![
            SocketGcItem {
                stop: Some(s("node")),
                pid: Some(7),
                mb: Some(12.5),
                why: s("left running"),
                kind: s("processes"),
                ..Default::default()
            },
            SocketGcItem {
                remove: Some(s("/tmp/x")),
                mb: Some(3.0),
                why: s("gone"),
                kind: s("scratch"),
                ..Default::default()
            },
            SocketGcItem { keep: Some(s("/w")), why: s("work in it"), kind: s("worktrees"), ..Default::default() },
            SocketGcItem {
                delete: Some(s("iPhone")),
                udid: Some(s("U-1")),
                mb: Some(1.5),
                why: s("despawned"),
                kind: s("simulators"),
                ..Default::default()
            },
        ];
        let dry = SocketNodeGcPlanAnswer {
            ok: true,
            dry_run: true,
            plan: plan.clone(),
            despawned_known: Some(true),
            uv: Some(s("uv cache prune")),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&dry, &["uv"])),
            concat!(
                r#"{"ok":true,"dry_run":true,"plan":["#,
                r#"{"stop":"node","pid":7,"mb":12.5,"why":"left running","kind":"processes"},"#,
                r#"{"remove":"/tmp/x","mb":3.0,"why":"gone","kind":"scratch"},"#,
                r#"{"keep":"/w","why":"work in it","kind":"worktrees"},"#,
                r#"{"delete":"iPhone","udid":"U-1","mb":1.5,"why":"despawned","kind":"simulators"}],"#,
                r#""despawned_known":true,"uv":"uv cache prune"}"#
            )
        );
        let no_uv =
            SocketNodeGcPlanAnswer { ok: true, dry_run: true, despawned_known: Some(false), ..Default::default() };
        assert_eq!(
            text(answer(&no_uv, &["uv"])),
            r#"{"ok":true,"dry_run":true,"plan":[],"despawned_known":false,"uv":null}"#
        );
        let done = SocketNodeGcAnswer {
            ok: true,
            plan: vec![plan[1].clone()],
            despawned_known: Some(true),
            stopped: 1,
            stopped_mb: 12.5,
            removed: 1,
            removed_mb: 3.0,
            kinds: [(s("scratch"), SocketGcTotal { n: 1, mb: 3.0, ..Default::default() })].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&done, &["uv"])),
            r#"{"ok":true,"dry_run":false,"plan":[{"remove":"/tmp/x","mb":3.0,"why":"gone","kind":"scratch"}],"despawned_known":true,"stopped":1,"stopped_mb":12.5,"removed":1,"removed_mb":3.0,"kinds":{"scratch":{"n":1,"mb":3.0}},"uv":null}"#
        );
    }

    #[test]
    fn session_ops_answer_as_they_did() {
        let a = SocketSessionListAnswer {
            ok: true,
            sessions: vec![SocketSessionSummary {
                agent: agent("scene"),
                pane: s("p1"),
                state: s("idle"),
                since: Some(1761000000.5),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &[])),
            r#"{"ok":true,"sessions":[{"agent":{"id":"mem_3","name":"scene"},"pane":"p1","state":"idle","since":1761000000.5}]}"#
        );
        let a = SocketSessionListAnswer { ok: true, ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"sessions":[]}"#);
        // start: new, existing, a question, hooked
        let a = SocketSessionStartAnswer { ok: true, pane: s("p1"), state: s("idle"), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"pane":"p1","state":"idle"}"#);
        let a = SocketSessionStartAnswer {
            ok: true,
            pane: s("p1"),
            state: s("idle"),
            existing: Some(true),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"pane":"p1","state":"idle","existing":true}"#);
        let a = SocketSessionStartAnswer {
            ok: true,
            pane: s("p1"),
            state: s("blocked"),
            question: Some(s("Trust?")),
            hooked: Some(true),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &[])),
            r#"{"ok":true,"pane":"p1","state":"blocked","question":"Trust?","hooked":true}"#
        );
        // status: open and missing
        let a = SocketSessionStatusAnswer { ok: true, pane: Some(s("p1")), state: s("idle"), ..Default::default() };
        assert_eq!(text(answer(&a, &["pane"])), r#"{"ok":true,"pane":"p1","state":"idle"}"#);
        let a = SocketSessionStatusAnswer { ok: true, state: s("missing"), ..Default::default() };
        assert_eq!(text(answer(&a, &["pane"])), r#"{"ok":true,"pane":null,"state":"missing"}"#);
        // prompt, stop, report
        let a = SocketSessionPromptAnswer { ok: true, state: s("working"), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"state":"working"}"#);
        assert_eq!(text(answer(&SocketSessionStopAnswer { ok: true, ..Default::default() }, &[])), r#"{"ok":true}"#);
        let a = SocketSessionStopAnswer { ok: true, stopped: Some(true), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"stopped":true}"#);
        let a = SocketSessionReportAnswer { ok: true, applied: false, ..Default::default() };
        assert_eq!(text(answer(&a, &[]).with_id(json!(15))), r#"{"ok":true,"applied":false,"id":15}"#);
    }

    #[test]
    fn agent_move_ops_answer_as_they_did() {
        let a = SocketAgentMoveInNodeAnswer {
            ok: true,
            machine: machine("studio"),
            state: s("in_node"),
            pane: s("p1"),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"machine":{"id":"machine_2","name":"studio"},"state":"in_node","pane":"p1"}"#);
        let a = SocketAgentMoveCheckAnswer {
            ok: true,
            machine: machine("studio"),
            session_id: s("d8a4de48-cc41-44ab-850e-08769572238c"),
            folder: s("/Users/x/scene"),
            state: s("suspended"),
            pid: Some(4242),
            servers: vec![s("pointman")],
            left_out: vec![],
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &["pid"])),
            r#"{"ok":true,"machine":{"id":"machine_2","name":"studio"},"session_id":"d8a4de48-cc41-44ab-850e-08769572238c","folder":"/Users/x/scene","state":"suspended","pid":4242,"servers":["pointman"],"left_out":[]}"#
        );
        let a = SocketAgentMoveCheckAnswer { state: s("closed"), ..a };
        assert!(text(answer(&SocketAgentMoveCheckAnswer { pid: None, ..a }, &["pid"])).contains(r#""pid":null"#));
        // status: a move, and none
        let a = SocketAgentMoveStatusAnswer {
            ok: true,
            agent: agent("scene"),
            state: s("moving"),
            steps: vec![SocketMoveStep { at: 1761000000.25, text: s("found it"), ..Default::default() }],
            machine: machine("studio"),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &["new_pane", "why"])),
            r#"{"ok":true,"agent":{"id":"mem_3","name":"scene"},"state":"moving","new_pane":null,"why":null,"steps":[{"at":1761000000.25,"text":"found it"}],"machine":{"id":"machine_2","name":"studio"}}"#
        );
        let none = SocketAgentMoveStatusAnswer {
            ok: true,
            agent: agent("scene"),
            state: s("none"),
            machine: machine("studio"),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&none, &[])),
            r#"{"ok":true,"agent":{"id":"mem_3","name":"scene"},"state":"none","steps":[],"machine":{"id":"machine_2","name":"studio"}}"#
        );
        let a = SocketAgentMoveCancelAnswer { ok: true, cancelled: true, state: s("waiting"), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"cancelled":true,"state":"waiting"}"#);
    }

    #[test]
    fn agent_restart_ops_answer_as_they_did() {
        let a = SocketAgentRestartAnswer {
            ok: true,
            build: s("abc"),
            dry_run: true,
            sessions: vec![
                SocketRestartPlan {
                    agent: agent("loupe"),
                    pane: Some(s("p1")),
                    state: s("idle"),
                    will: s("restart"),
                    current: false,
                    ..Default::default()
                },
                SocketRestartPlan {
                    agent: agent("gone"),
                    state: s("missing"),
                    will: s("none"),
                    why: Some(s("no session in this node")),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &["pane", "why"])),
            r#"{"ok":true,"build":"abc","dry_run":true,"sessions":[{"agent":{"id":"mem_7","name":"loupe"},"pane":"p1","state":"idle","will":"restart","why":null,"current":false},{"agent":{"id":"mem_9","name":"gone"},"pane":null,"state":"missing","will":"none","why":"no session in this node","current":false}]}"#
        );
        let a = SocketAgentRestartStatusAnswer {
            ok: true,
            build: s("abc"),
            restarts: vec![SocketRestartState {
                agent: agent("loupe"),
                state: s("waiting"),
                waiting_on: Some(s("working")),
                asked: 1761000000.5,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &["waiting_on", "pane", "why", "at"])),
            r#"{"ok":true,"build":"abc","restarts":[{"agent":{"id":"mem_7","name":"loupe"},"state":"waiting","waiting_on":"working","pane":null,"why":null,"asked":1761000000.5,"at":null}]}"#
        );
        let a = SocketAgentRestartCancelAnswer { ok: true, cancelled: vec![s("loupe")], ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"cancelled":["loupe"]}"#);
    }

    #[test]
    fn ext_and_person_ops_answer_as_they_did() {
        let a = SocketExtCallAnswer {
            ok: true,
            result: Some(pb_value(&json!({"rev": 3, "items": [1, 2]}))).into(),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"result":{"items":[1,2],"rev":3}}"#);
        let a = SocketExtWaitAnswer { ok: true, data: Some(pb_value(&json!({"rev": 7}))).into(), ..Default::default() };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"data":{"rev":7}}"#);
        let a = SocketExtWaitAnswer {
            ok: true,
            data: Some(pb_value(&Value::Null)).into(),
            timeout: Some(true),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &[])), r#"{"ok":true,"data":null,"timeout":true}"#);
        let a = SocketPersonAskAnswer {
            approval: s("appr_1"),
            state: s("approved"),
            ends_at: Some(s("2026-10-24T23:30:00Z")),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&a, &["ends_at"])),
            r#"{"approval":"appr_1","state":"approved","ends_at":"2026-10-24T23:30:00Z"}"#
        );
        let a = SocketPersonAskAnswer { approval: s("appr_1"), state: s("approved"), ..Default::default() };
        assert_eq!(text(answer(&a, &["ends_at"])), r#"{"approval":"appr_1","state":"approved","ends_at":null}"#);
        let a = SocketPersonCallAnswer {
            status: Some(200),
            body: Some(json!({"ok": true}).to_string()),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &["status"])), r#"{"status":200,"body":{"ok":true}}"#);
    }

    #[test]
    fn the_cli_sends_each_op_as_it_did() {
        let sent = |op: &str, id: Option<Value>, m: &dyn Fn() -> Line| {
            let _ = (op, &id);
            text(m())
        };
        let _ = sent;
        let move_ask = SocketAgentMoveRequest {
            agent: by_name("scene"),
            session_id: Some(s("d8a4de48-cc41-44ab-850e-08769572238c")),
            mcp_servers: vec![s("linear")],
            fresh: Some(true),
            folder: Some(s("/w")),
            ..Default::default()
        };
        assert_eq!(
            text(request(Some("agent.move"), None, &move_ask)),
            r#"{"op":"agent.move","agent":{"name":"scene"},"session_id":"d8a4de48-cc41-44ab-850e-08769572238c","mcp_servers":["linear"],"fresh":true,"folder":"/w"}"#
        );
        let named = SocketHandleRequest { agent: by_name("scene"), ..Default::default() };
        assert_eq!(
            text(request(Some("agent.move.status"), None, &named)),
            r#"{"op":"agent.move.status","agent":{"name":"scene"}}"#
        );
        let r = SocketAgentRestartRequest {
            agents: vec![crate::types::pointman::v1::MemberRef { name: "a".into(), ..Default::default() }],
            dry_run: Some(false),
            outdated: Some(true),
            ..Default::default()
        };
        assert_eq!(
            text(request(Some("agent.restart"), None, &r)),
            r#"{"op":"agent.restart","agents":[{"name":"a"}],"dry_run":false,"outdated":true}"#
        );
        let r = SocketAgentRestartCancelRequest { agents: vec![crate::types::pointman::v1::MemberRef { name: "a".into(), ..Default::default() }], ..Default::default() };
        assert_eq!(
            text(request(Some("agent.restart.cancel"), None, &r)),
            r#"{"op":"agent.restart.cancel","agents":[{"name":"a"}]}"#
        );
        assert_eq!(
            text(request(Some("agent.restart.status"), None, &SocketEmptyRequest::default())),
            r#"{"op":"agent.restart.status"}"#
        );
        let r = SocketNodeGcRequest { dry_run: Some(true), ..Default::default() };
        assert_eq!(text(request(Some("node.gc"), None, &r)), r#"{"op":"node.gc","dry_run":true}"#);
        let ask = SocketPersonAskRequest {
            command: s("pointman vault list"),
            summary: s("List the workspace's secrets"),
            routes: vec![SocketRoute {
                method: s("GET"),
                path: s("/v1/workspaces/{ws}/secrets"),
                ..Default::default()
            }],
            limit: Some(1),
            ..Default::default()
        };
        assert_eq!(
            text(request(Some("person.ask"), Some(&json!(0)), &ask)),
            r#"{"id":0,"op":"person.ask","command":"pointman vault list","summary":"List the workspace's secrets","routes":[{"method":"GET","path":"/v1/workspaces/{ws}/secrets"}],"limit":1}"#
        );
        let call = SocketPersonCallRequest {
            method: s("POST"),
            path: s("/v1/x"),
            body: Some(json!({"a": 1}).to_string()),
            ..Default::default()
        };
        assert_eq!(
            text(request(Some("person.call"), Some(&json!(2)), &call)),
            r#"{"id":2,"op":"person.call","method":"POST","path":"/v1/x","body":{"a":1}}"#
        );
        // a call line has no op; an update has an object
        let line = SocketCallRequest {
            id: Some(pb_value(&json!(3))).into(),
            headers: [(s("authorization"), s("Bearer s"))].into_iter().collect(),
            body: Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string()),
            ..Default::default()
        };
        assert_eq!(
            text(request(None, None, &line)),
            r#"{"id":3,"headers":{"authorization":"Bearer s"},"body":{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#
        );
        let kinds = |k: &[&str]| SocketOfferChange {
            kinds: Some(SocketKindList { kinds: k.iter().map(|k| k.to_string()).collect(), ..Default::default() }).into(),
            ..Default::default()
        };
        assert_eq!(text(update_request(&json!(1), &kinds(&["node_ping"]))), r#"{"id":1,"update":{"kinds":["node_ping"]}}"#);
        assert_eq!(text(update_request(&json!(1), &kinds(&[]))), r#"{"id":1,"update":{"kinds":[]}}"#);
        // extensions as the offer has them, and read back; a part left out stays left out
        let line = r#"{"id":2,"update":{"extensions":[{"id":"rota","version":"0.5.1","state":"running"}]}}"#;
        let (id, change) = read_update(line).unwrap();
        assert_eq!((id, change.kinds.as_option().is_some(), change.extensions.as_option().map(|e| e.extensions.len())), (json!(2), false, Some(1)));
        assert_eq!(text(update_request(&json!(2), &change)), line);
        let body = SocketUpdateBody { kinds: vec![s("node_ping")], sent: false, ..Default::default() };
        assert_eq!(update_body(&body), r#"{"kinds":["node_ping"],"extensions":[],"sent":false}"#);
    }

    #[test]
    fn the_two_lines_answer_as_they_did() {
        let a = SocketCallAnswer {
            id: Some(pb_value(&json!(5))).into(),
            status: 503,
            body: None,
            error: Some(s("the node isn't connected")),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &["body"])), r#"{"id":5,"status":503,"body":null,"error":"the node isn't connected"}"#);
        let a = SocketCallAnswer {
            id: Some(pb_value(&json!("abc"))).into(),
            status: 200,
            body: Some(json!({"jsonrpc": "2.0", "id": 1, "result": {}}).to_string()),
            ..Default::default()
        };
        assert_eq!(text(answer(&a, &[])), r#"{"id":"abc","status":200,"body":{"jsonrpc":"2.0","id":1,"result":{}}}"#);
        let u = SocketCallAnswer {
            id: Some(pb_value(&json!(6))).into(),
            status: 200,
            body: Some(json!({"kinds": ["node_ping"], "extensions": [], "sent": false}).to_string()),
            ..Default::default()
        };
        assert_eq!(
            text(answer(&u, &[])),
            r#"{"id":6,"status":200,"body":{"kinds":["node_ping"],"extensions":[],"sent":false}}"#
        );
    }

    #[test]
    fn a_forwarded_body_is_kept_byte_for_byte() {
        let body = r#"{"z":1,  "a":5.0,"big":18446744073709551615,"f":1e-7,"s":"\u00e9"}"#;
        let line = format!(r#"{{"id":9,"headers":{{}},"body":{body}}}"#);
        let got = read::<SocketCallRequest>(&line).unwrap();
        assert_eq!(got.body.as_deref(), Some(body));
        assert_eq!(text(request(None, None, &got)), format!(r#"{{"id":9,"body":{body}}}"#));
        // none is null on the way back
        let a = SocketCallAnswer { status: 200, ..Default::default() };
        assert_eq!(text(answer(&a, &["id", "body"])), r#"{"id":null,"status":200,"body":null}"#);
        assert!(read::<SocketCallAnswer>(r#"{"id":1,"status":200,"body":null}"#).unwrap().body.is_none());
    }

    /// A CLI and a node can be different builds: the node that took `agent.restart` before this read it with a
    /// serde default on every field, so a line without `handles` (or `dry_run`, `outdated`) is every session.
    #[test]
    fn an_older_node_takes_a_restart_line_without_handles() {
        #[derive(serde::Deserialize, Debug, Default)]
        struct OldAsk {
            #[serde(default)]
            handles: Vec<String>,
            #[serde(default)]
            dry_run: bool,
            #[serde(default)]
            outdated: bool,
        }
        for sent in [
            request(Some("agent.restart.status"), None, &SocketEmptyRequest::default()),
            request(Some("agent.restart"), None, &SocketAgentRestartRequest { outdated: Some(true), ..Default::default() }),
            request(Some("agent.restart.cancel"), None, &SocketAgentRestartCancelRequest::default()),
        ] {
            let old: OldAsk = serde_json::from_str(&sent.to_json()).unwrap();
            assert!(old.handles.is_empty(), "{}", sent.to_json());
            let _ = (old.dry_run, old.outdated);
        }
    }
}
