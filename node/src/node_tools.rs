//! The node's own MCP tools (TYPES-14; proto/pointman/node/v1/node_tools.proto): what an agent's session asks of the
//! node it runs on, not of core. Each NodeToolService method agents may call is a tool named, described and taking its
//! inputs as core's typed tools are (cli/doors.rs `node_tools`, as core's doors.py; the input schema by typed/mcp.py's
//! rules). This table gives each its gate, whether a session's list has it now, and its handler.
//!
//! A session's tools/list gains each tool whose gate passes, after core's (socket.rs). Its tools/call to one is read
//! strictly as the request (no input the tool doesn't take, each of its type, the request's rules checked), answered by
//! the handler, and said as core's tools say an answer (cli/printer.rs, core's text.py), each picture (a `media` field)
//! right after the words of the message that holds it.

use std::sync::{Arc, OnceLock};

use buffa_descriptor::{DescriptorPool, DynamicMessage, FieldDescriptor, FieldKind, MessageDescriptor, ScalarType};
use buffa_descriptor::{ReflectMessage, SingularKind, Value as Reflected};
use serde_json::{json, Map, Value};

use crate::call_sight::{self, Region};
use crate::cli::doors::{self, Field, NodeTool};
use crate::cli::typed;
use crate::extensions::BoxFuture;
use crate::socket::Ctx;
use crate::types;
use crate::types::pointman::node::v1::{LookRequest, LookResponse, LookShown};

/// What a handler says in place of an answer.
#[derive(Debug, PartialEq)]
pub enum Said {
    /// Words that aren't an error (look's "nothing is shared").
    Words(String),
    /// Why it couldn't.
    Error(String),
}

/// A tool's handler: the session's request (standard JSON, read and checked), its response (standard JSON).
type Handler = for<'a> fn(&'a Ctx, &'a str, Value) -> BoxFuture<'a, Result<Value, Said>>;

/// Each NodeToolService method: when a session's list has its tool, and what answers it.
struct Entry {
    method: &'static str,
    gate: fn(&Ctx, &str) -> bool,
    handler: Handler,
}

const TABLE: &[Entry] = &[
    // VOICE-33: what's shared in the session's call; it has the tool only while it's in one
    Entry { method: "Look", gate: in_call, handler: look },
];

/// The node's tools: each door with its entry, in the .proto's order. A method with no entry has no tool (the table
/// test holds them equal).
fn tools() -> &'static [(NodeTool, &'static Entry)] {
    static TOOLS: OnceLock<Vec<(NodeTool, &'static Entry)>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        doors::node_tools(types::pool())
            .into_iter()
            .filter_map(|t| TABLE.iter().find(|e| e.method == t.method).map(|e| (t, e)))
            .collect()
    })
}

/// The node's tools' names, so that the relay (`pointman mcp`) needn't derive the doors to know them; a test holds it
/// to them.
pub const NAMES: [&str; 1] = ["look"];

/// Whether `name` is one of the node's tools, whatever its gate says (relay.rs keeps core's list without them).
pub fn is_node_tool(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Whether any of the node's tools is open to this session now: only then is its call read here (and the doors
/// derived, once).
pub fn any_open(ctx: &Ctx, session: &str) -> bool {
    TABLE.iter().any(|e| (e.gate)(ctx, session))
}

/// The tools this session's list gains now, as tools/list gives each: its name, description and input schema. Each
/// comes with the session, not behind its harness's tool search, as core's `always_load` ones do (typed/mcp.py): a
/// search first makes an agent's first look in a call slower.
pub fn listed(ctx: &Ctx, session: &str) -> Vec<Value> {
    tools()
        .iter()
        .filter(|(_, e)| (e.gate)(ctx, session))
        .map(|(t, _)| {
            let mut tool = definition(t);
            tool["_meta"] = json!({"anthropic/alwaysLoad": true});
            tool
        })
        .collect()
}

/// A tool as tools/list gives it: its name, description and input schema, derived from its .proto (the gateway's too).
pub fn definition(t: &NodeTool) -> Value {
    json!({"name": t.mcp, "description": t.doc, "inputSchema": input_schema(t)})
}

/// Core's tool list with the node's tools open to this session after its own, in place of any of core's of the same
/// name; as it is when it isn't a list.
pub fn with_node_tools(
    body: Option<Box<serde_json::value::RawValue>>,
    ours: Vec<Value>,
) -> Option<Box<serde_json::value::RawValue>> {
    let Some(mut v) = body.as_deref().and_then(|b| serde_json::from_str::<Value>(b.get()).ok()) else { return body };
    let Some(tools) = v.pointer_mut("/result/tools").and_then(Value::as_array_mut) else { return body };
    tools.retain(|t| !ours.iter().any(|o| o["name"] == t["name"]));
    tools.extend(ours);
    serde_json::value::to_raw_value(&v).ok().or(body)
}

/// A session's tools/call: the MCP result when `name` is one of the node's tools open to it, else None (core's).
pub async fn call(ctx: &Ctx, session: &str, name: &str, arguments: &Value) -> Option<Value> {
    let (tool, entry) = tools().iter().find(|(t, e)| t.mcp == name && (e.gate)(ctx, session))?;
    let got = match request(tool, arguments) {
        Ok(req) => (entry.handler)(ctx, session, req).await,
        Err(why) => Err(Said::Error(why)),
    };
    Some(answer(tool, got))
}

/// A handler's answer as an MCP tool's result: the response's words, each picture right after the words of the
/// message that holds it; or its words, an error or not.
fn answer(tool: &NodeTool, got: Result<Value, Said>) -> Value {
    let out = match got {
        Ok(out) => out,
        Err(Said::Words(text)) => return json!({"content": [{"type": "text", "text": text}], "isError": false}),
        Err(Said::Error(text)) => return json!({"content": [{"type": "text", "text": text}], "isError": true}),
    };
    match crate::cli::printer::with_pictures(&tool.output, &out) {
        Ok(parts) => {
            let mut content = vec![];
            for (words, pictures) in parts {
                if let Some(text) = words {
                    content.push(json!({"type": "text", "text": text}));
                }
                for (kind, data) in pictures {
                    content.push(json!({"type": "image", "data": data, "mimeType": kind}));
                }
            }
            json!({"content": content})
        }
        Err(e) => json!({"content": [{"type": "text", "text": format!("{}: {e:#}", tool.mcp)}], "isError": true}),
    }
}

// ------------------------------------------------------------------ the tools

fn in_call(ctx: &Ctx, session: &str) -> bool {
    ctx.sight.as_ref().is_some_and(|s| s.in_call(session).is_some())
}

/// Look (VOICE-33): the newest picture of each share in the session's call, or one share's, or a part of it.
fn look<'a>(ctx: &'a Ctx, session: &'a str, req: Value) -> BoxFuture<'a, Result<Value, Said>> {
    Box::pin(async move {
        let req: LookRequest = serde_json::from_value(req).map_err(|e| Said::Error(e.to_string()))?;
        let sight = ctx.sight.as_ref().ok_or_else(|| Said::Error("you aren't in a call".into()))?;
        let region = match req.region.as_option() {
            Some(r) => Some(Region::new(r.x, r.y, r.w, r.h).map_err(Said::Error)?),
            None => None,
        };
        let share = req.share.as_option().map(|s| s.id.clone());
        let shown = sight.look_for(session, share, region).await.map_err(|why| {
            // nothing shared is an answer, not a failure (the agent looks again later)
            if why == call_sight::NOTHING {
                Said::Words(why)
            } else {
                Said::Error(why)
            }
        })?;
        let shown =
            shown.into_iter().map(|s| LookShown { caption: s.caption, jpeg: s.jpeg, ..Default::default() }).collect();
        serde_json::to_value(LookResponse { shown, ..Default::default() }).map_err(|e| Said::Error(e.to_string()))
    })
}

// ------------------------------------------------------------------ inputs

/// typed/mcp.py's input schema of a tool, as core lists its own (pydantic's, for each input's annotation): each input
/// in the request's order, with its comment and what its type and limits add (`described`), unset ones null by
/// default. Only the kinds NodeToolService's requests take are ported: text, numbers, true or false, a message (a
/// Struct too) as its JSON object, one or a list of them, and one reference's half.
pub fn input_schema(tool: &NodeTool) -> Value {
    let pool = types::pool();
    let req = pool.message_by_name(&tool.input).expect("a node tool's request is in the descriptors");
    let mut properties = Map::new();
    let mut required = vec![];
    for d in &tool.fields {
        let one = match d.half.as_deref() {
            Some(half) => half_annotation(pool, req, d, half),
            None => annotation(pool, leaf(pool, req, &d.at).expect("a door's input is a field of its request")),
        };
        let one = one.unwrap_or_else(|why| panic!("{}.{}: {why}", tool.mcp, d.name));
        let mut p = if d.required {
            required.push(Value::String(d.name.clone()));
            one
        } else {
            // (pydantic makes a union with None one anyOf: `str | int | None`)
            let mut any = match one {
                Value::Object(mut o) if o.len() == 1 && o.get("anyOf").is_some_and(Value::is_array) => {
                    o.remove("anyOf").and_then(|a| a.as_array().cloned()).unwrap_or_default()
                }
                one => vec![one],
            };
            any.push(json!({"type": "null"}));
            let mut p = Map::new();
            p.insert("anyOf".into(), Value::Array(any));
            p.insert("default".into(), Value::Null);
            Value::Object(p)
        };
        p["description"] = Value::String(described(d));
        p["title"] = Value::String(title(&d.name));
        properties.insert(d.name.clone(), p);
    }
    let mut schema = json!({"properties": properties});
    if !required.is_empty() {
        schema["required"] = Value::Array(required);
    }
    schema["title"] = Value::String(format!("{}Arguments", tool.mcp));
    schema["type"] = Value::String("object".into());
    schema
}

/// The field a door's input fills: `at`'s names from the request down (typed/mcp.py `leaf`).
fn leaf<'a>(pool: &'a DescriptorPool, req: &'a MessageDescriptor, at: &[String]) -> Option<&'a FieldDescriptor> {
    let (mut m, mut f) = (req, None);
    for name in at {
        let here = m.field_by_name(name)?;
        if let FieldKind::Singular(SingularKind::Message(i)) = here.kind() {
            m = pool.message(i);
        }
        f = Some(here);
    }
    f
}

/// An input's JSON schema type (typed/mcp.py `annotation`, as pydantic writes it).
fn annotation(pool: &DescriptorPool, f: &FieldDescriptor) -> Result<Value, String> {
    let one = |k: SingularKind| -> Result<Value, String> {
        Ok(match k {
            SingularKind::Scalar(ScalarType::Bool) => json!({"type": "boolean"}),
            SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => json!({"type": "number"}),
            SingularKind::Scalar(ScalarType::String | ScalarType::Bytes) => json!({"type": "string"}),
            SingularKind::Scalar(_) => json!({"type": "integer"}),
            SingularKind::Message(i)
                if plain_message(pool.message(i)) || pool.message(i).full_name() == "google.protobuf.Struct" =>
            {
                json!({"additionalProperties": true, "type": "object"})
            }
            SingularKind::Message(i) => {
                return Err(format!("{} as an input isn't ported", pool.message(i).full_name()))
            }
            SingularKind::Enum(_) => return Err("an enum as an input isn't ported".into()),
        })
    };
    match f.kind() {
        FieldKind::Singular(k) => one(k),
        FieldKind::List(k) => Ok(json!({"items": one(k)?, "type": "array"})),
        FieldKind::Map { .. } => Err("a map as an input isn't ported".into()),
    }
}

/// A reference's half as an input (typed/mcp.py `annotation`): its id as text or its number, its name as text. Only
/// one reference is ported, not a list of them.
fn half_annotation(pool: &DescriptorPool, req: &MessageDescriptor, d: &Field, half: &str) -> Result<Value, String> {
    let r = leaf(pool, req, &d.at[..d.at.len() - 1]).ok_or("a reference's half outside its request")?;
    if !matches!(r.kind(), FieldKind::Singular(SingularKind::Message(_))) {
        return Err("a list of references as an input isn't ported".into());
    }
    Ok(if half == "id" { json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}) } else { json!({"type": "string"}) })
}

/// A message given as its JSON object: not an id, a ref, a time, a block or one of Google's, which typed/mcp.py takes
/// otherwise.
fn plain_message(m: &MessageDescriptor) -> bool {
    let id = m.fields().len() == 1 && m.fields()[0].name() == "value";
    let short = m.full_name().rsplit('.').next().unwrap_or("");
    !id && !short.ends_with("Ref") && !m.full_name().starts_with("google.") && m.full_name() != "pointman.v1.Block"
}

/// An input's description: its comment, then what its door type and limits say that its JSON type doesn't
/// (typed/mcp.py `described`).
fn described(d: &Field) -> String {
    const PLAIN: [&str; 4] = ["text", "integer", "number", "true or false"];
    let base = d.typ.strip_prefix("list of ").unwrap_or(&d.typ);
    let mut more: Vec<String> = vec![];
    if !(PLAIN.contains(&base) || d.typ.starts_with("one of") || d.typ.starts_with("list of one of")) {
        more.push(
            match d.typ.as_str() {
                "duration" => "a duration: 90s, 45m or 1h30m",
                "time" => "a time, RFC 3339: 2026-10-24T09:00:00Z",
                "channel id" => "ch_N, or @handle for your DM with them",
                other => other,
            }
            .to_string(),
        );
    }
    more.extend(d.limits.iter().cloned());
    let text = if more.is_empty() { d.doc.clone() } else { format!("{} ({})", d.doc, more.join("; ")) };
    text.trim().to_string()
}

/// A field's title as pydantic gives it: Python's `name.replace("_", " ").title()`.
fn title(name: &str) -> String {
    let mut out = String::new();
    let mut after_letter = false;
    for c in name.replace('_', " ").chars() {
        if c.is_alphabetic() {
            out.extend(if after_letter { c.to_lowercase().collect::<Vec<_>>() } else { c.to_uppercase().collect() });
            after_letter = true;
        } else {
            out.push(c);
            after_letter = false;
        }
    }
    out
}

/// A tools/call's arguments as the tool's request, in standard JSON: strictly, as core's tools take theirs and more
/// so. Each input must be one the tool takes, of its type; a message's fields must be its own, the ones it marks
/// REQUIRED given; then the request's rules (buf.validate) are checked.
fn request(tool: &NodeTool, arguments: &Value) -> Result<Value, String> {
    let pool = types::pool();
    let req = pool.message_by_name(&tool.input).ok_or_else(|| format!("no {} in the descriptors", tool.input))?;
    let given = match arguments {
        Value::Null => Map::new(),
        Value::Object(o) => o.clone(),
        other => return Err(format!("arguments: an object of the tool's inputs, not {other}")),
    };
    let names: Vec<&str> = tool.fields.iter().map(|d| d.name.as_str()).collect();
    if let Some(unknown) = given.keys().find(|k| !names.contains(&k.as_str())) {
        return Err(format!("{unknown}: {} takes no such input (it takes {})", tool.mcp, names.join(", ")));
    }
    let mut body = Map::new();
    for d in &tool.fields {
        let v = match given.get(&d.name) {
            None | Some(Value::Null) if d.required => return Err(format!("{}: missing", d.name)),
            None | Some(Value::Null) => continue,
            Some(v) => v,
        };
        let f = leaf(pool, req, &d.at).ok_or_else(|| format!("{}: not a field of {}", d.name, tool.input))?;
        // into the messages above it (typed/mcp.py: a task's `work`)
        let (mut at, mut m) = (&mut body, req);
        for name in &d.at[..d.at.len() - 1] {
            let g = m.field_by_name(name).ok_or_else(|| format!("{}: not a field of {}", d.name, tool.input))?;
            if let FieldKind::Singular(SingularKind::Message(i)) = g.kind() {
                m = pool.message(i);
            }
            at = at.entry(g.json_name().to_string()).or_insert_with(|| json!({})).as_object_mut().ok_or("a message")?;
        }
        let value = match d.half.as_deref() {
            Some(half) => half_given(pool, req, d, half, v),
            None => input(pool, f, v),
        };
        at.insert(f.json_name().to_string(), value.map_err(|why| format!("{}: {why}", d.name))?);
    }
    let body = Value::Object(body);
    strict(pool, req, &body, "")?;
    check(pool, req, &body, "")?;
    Ok(body)
}

/// One input's value as its field's JSON, of the field's type.
fn input(pool: &DescriptorPool, f: &FieldDescriptor, v: &Value) -> Result<Value, String> {
    let one = |k: SingularKind, v: &Value| -> Result<Value, String> {
        let ok = match k {
            SingularKind::Scalar(ScalarType::Bool) => v.is_boolean(),
            SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => v.is_number(),
            SingularKind::Scalar(ScalarType::String | ScalarType::Bytes) => v.is_string(),
            SingularKind::Scalar(_) => v.is_i64() || v.is_u64(),
            SingularKind::Message(i) => v.is_object() && plain_message(pool.message(i)),
            SingularKind::Enum(_) => false,
        };
        let kind = match k {
            SingularKind::Scalar(ScalarType::Bool) => "true or false",
            SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => "a number",
            SingularKind::Scalar(ScalarType::String | ScalarType::Bytes) => "text",
            SingularKind::Scalar(_) => "a whole number",
            _ => "an object",
        };
        if ok {
            Ok(v.clone())
        } else {
            Err(format!("{kind}, not {v}"))
        }
    };
    match (f.kind(), v) {
        (FieldKind::List(k), Value::Array(items)) => items.iter().map(|x| one(k, x)).collect(),
        // one given where a list goes is a list of one (typed/mcp.py `value`)
        (FieldKind::List(k), one_given) => Ok(Value::Array(vec![one(k, one_given)?])),
        (FieldKind::Singular(k), v) => one(k, v),
        (FieldKind::Map { .. }, _) => Err("a map isn't an input here".into()),
    }
}

/// A reference's half as given (typed/mcp.py `half`): a name without a leading @ or #; an id as its text, or its
/// number with its kind's prefix (3 in `share`: share_3).
fn half_given(pool: &DescriptorPool, req: &MessageDescriptor, d: &Field, half: &str, v: &Value) -> Result<Value, String> {
    let r = leaf(pool, req, &d.at[..d.at.len() - 1]).ok_or("a reference's half outside its request")?;
    let FieldKind::Singular(SingularKind::Message(i)) = r.kind() else {
        return Err("a list of references isn't an input here".into());
    };
    let text = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) if half == "id" && (n.is_i64() || n.is_u64()) => n.to_string(),
        other if half == "id" => return Err(format!("text or a whole number, not {other}")),
        other => return Err(format!("text, not {other}")),
    };
    Ok(Value::String(if half == "id" {
        typed::id(&typed::id_prefix(pool.message(i)).unwrap_or_default(), &text)
    } else {
        text.strip_prefix(['@', '#']).unwrap_or(&text).to_string()
    }))
}

/// `v` holds only `m`'s fields (by their JSON or .proto names), at any depth, and each field `m` marks REQUIRED
/// (google.api.field_behavior) inside a message given.
fn strict(pool: &Arc<DescriptorPool>, m: &MessageDescriptor, v: &Value, at: &str) -> Result<(), String> {
    let Value::Object(o) = v else { return Ok(()) };
    let here = |name: &str| if at.is_empty() { name.to_string() } else { format!("{at}.{name}") };
    for k in o.keys() {
        if !m.fields().iter().any(|f| f.json_name() == k || f.name() == k) {
            let theirs: Vec<&str> = m.fields().iter().map(FieldDescriptor::name).collect();
            return Err(format!("{}: no such field (it has {})", here(k), theirs.join(", ")));
        }
    }
    for f in m.fields() {
        let given = o.get(f.json_name()).or_else(|| o.get(f.name())).filter(|v| !v.is_null());
        if given.is_none() && !at.is_empty() && behaviors(pool, f).contains(&REQUIRED) {
            return Err(format!("{}: missing", here(f.name())));
        }
        let inner = match f.kind() {
            FieldKind::Singular(SingularKind::Message(i)) | FieldKind::List(SingularKind::Message(i)) => {
                pool.message(i)
            }
            _ => continue,
        };
        match given {
            Some(Value::Array(items)) => {
                for x in items {
                    strict(pool, inner, x, &here(f.name()))?;
                }
            }
            Some(one) => strict(pool, inner, one, &here(f.name()))?,
            None => {}
        }
    }
    Ok(())
}

/// google.api.FieldBehavior's REQUIRED.
const REQUIRED: i32 = 2;

fn behaviors(pool: &Arc<DescriptorPool>, f: &FieldDescriptor) -> Vec<i32> {
    match f.options().and_then(|o| doors::option(pool, o, "google.api.field_behavior")) {
        Some(Reflected::List(items)) => {
            items.iter().filter_map(|i| if let Reflected::EnumNumber(n) = i { Some(*n) } else { None }).collect()
        }
        Some(Reflected::EnumNumber(n)) => vec![n],
        _ => vec![],
    }
}

/// The request's rules (buf.validate) that NodeToolService's requests use, on what's given: a string's pattern and
/// length, a number's bounds, a list's size, and `required`. Others fail loudly here, so a new one is ported first.
fn check(pool: &Arc<DescriptorPool>, m: &MessageDescriptor, v: &Value, at: &str) -> Result<(), String> {
    let here = |name: &str| if at.is_empty() { name.to_string() } else { format!("{at}.{name}") };
    for f in m.fields() {
        let given = v.get(f.json_name()).or_else(|| v.get(f.name())).filter(|v| !v.is_null());
        let rules = match f.options().and_then(|o| doors::option(pool, o, "buf.validate.field")) {
            Some(Reflected::Message(r)) => Some(r),
            _ => None,
        };
        if let Some(r) = &rules {
            rule(r, given, &here(f.name()))?;
        }
        let inner = match f.kind() {
            FieldKind::Singular(SingularKind::Message(i)) | FieldKind::List(SingularKind::Message(i)) => {
                pool.message(i)
            }
            _ => continue,
        };
        match given {
            Some(Value::Array(items)) => {
                for x in items {
                    check(pool, inner, x, &here(f.name()))?;
                }
            }
            Some(one) => check(pool, inner, one, &here(f.name()))?,
            None => {}
        }
    }
    Ok(())
}

/// One field's rules on its value, when it's given (a proto3 scalar left out is its default, which these rules allow
/// by being left out: they're checked on what was given).
fn rule(r: &DynamicMessage, given: Option<&Value>, name: &str) -> Result<(), String> {
    let set = |m: &DynamicMessage| -> Vec<String> {
        m.message_descriptor()
            .fields()
            .iter()
            .filter(|f| m.field_by_number(f.number()).is_some())
            .map(|f| f.name().to_string())
            .collect()
    };
    for kind in set(r) {
        let inner = match doors::get(r, &kind) {
            Some(Reflected::Message(m)) => Some(m),
            _ => None,
        };
        match (kind.as_str(), inner) {
            ("required", _) => {
                if matches!(doors::get(r, "required"), Some(Reflected::Bool(true))) && given.is_none() {
                    return Err(format!("{name}: missing"));
                }
            }
            ("string", Some(s)) => {
                let Some(text) = given.and_then(Value::as_str) else { continue };
                for k in set(s) {
                    let n = doors::number(doors::get(s, &k)) as usize;
                    match k.as_str() {
                        "min_len" if text.chars().count() < n => {
                            return Err(format!("{name}: at least {n} characters"))
                        }
                        "max_len" if text.chars().count() > n => return Err(format!("{name}: at most {n} characters")),
                        "pattern" => {
                            let Some(Reflected::String(p)) = doors::get(s, "pattern") else { continue };
                            let re = regex::Regex::new(p).map_err(|e| format!("{name}: its pattern: {e}"))?;
                            if !re.is_match(text) {
                                return Err(format!("{name}: must match {p}, not {text:?}"));
                            }
                        }
                        "min_len" | "max_len" => {}
                        other => return Err(format!("{name}: the string rule {other} isn't ported to the node")),
                    }
                }
            }
            ("double" | "float", Some(d)) => {
                let Some(x) = given.and_then(Value::as_f64) else { continue };
                for k in set(d) {
                    let bound = match doors::get(d, &k) {
                        Some(Reflected::F64(b)) => *b,
                        Some(Reflected::F32(b)) => f64::from(*b),
                        _ => return Err(format!("{name}: the number rule {k} isn't ported to the node")),
                    };
                    let ok = match k.as_str() {
                        "gte" => x >= bound,
                        "gt" => x > bound,
                        "lte" => x <= bound,
                        "lt" => x < bound,
                        other => return Err(format!("{name}: the number rule {other} isn't ported to the node")),
                    };
                    if !ok {
                        let said = match k.as_str() {
                            "gte" => "at least",
                            "gt" => "over",
                            "lte" => "at most",
                            _ => "under",
                        };
                        return Err(format!("{name}: {said} {}, not {x}", number(bound)));
                    }
                }
            }
            ("repeated", Some(l)) => {
                let Some(items) = given.and_then(Value::as_array) else { continue };
                for k in set(l) {
                    let n = doors::number(doors::get(l, &k)) as usize;
                    match k.as_str() {
                        "min_items" if items.len() < n => return Err(format!("{name}: at least {n}")),
                        "max_items" if items.len() > n => return Err(format!("{name}: at most {n}")),
                        "min_items" | "max_items" => {}
                        other => return Err(format!("{name}: the list rule {other} isn't ported to the node")),
                    }
                }
            }
            (other, _) => return Err(format!("{name}: the rule {other} isn't ported to the node")),
        }
    }
    Ok(())
}

/// 0.5 as 0.5, 1.0 as 1.
fn number(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

#[cfg(test)]
mod tests;
