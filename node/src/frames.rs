//! The stream's frames (docs/dev/stream.md) as stream.proto's Frame, and back (TYPES-6, docs/dev/types.md): the node's
//! half of core's typed/stream.py, which is the spec, and proto/fixtures/stream holds both to the same frames.
//!
//! Until the switch (TYPES-12) the wire is today's `{"t": …}` objects, which proto.rs, stream.rs, terminals.rs and
//! the panes build and read as they do now. [`typed`] reads one of today's frames as a Frame, [`today`] writes a Frame
//! as today's frame, and the `From` impls below type proto.rs's own (`Hello`, `Update`, `Call`; `Incoming::typed`). A frame comes back the same as it went in, the same being what its readers take alike: a field left
//! out, null or empty, and a number by its value (2 and 2.0).
//!
//! - **hello and welcome** are a node's or an app's: an app's hello says `kind: "app"`, an app's welcome names its
//!   `app`.
//! - **Lists stay open:** a kind or an op this side doesn't know is None (skipped), and so is a frame with a field of
//!   the wrong type: never an error.
//! - **Ids** are their messages (`term_7` a TerminalId, a command's 412 the JobId `job_412`), times Timestamps (a
//!   command's `created_at` in unix seconds, a driver's `until`) and Durations (welcome's `ping`, `pane_resume`,
//!   `term_resume`, in seconds today), a terminal's and a page's bytes base64 both ways, a file's `last` is `!more`.
//! - **A command's params** are its kind's message (jobs.proto's JobParams, through jobparams.rs), an extension's
//!   command's whole: they come back as that message carries them, a null or empty field left out.
//! - **What stays free-form** (a call's query and body, a reply's body, a board, a patch's values, a pane input's
//!   fields, a target) comes back with its whole numbers as integers: a Struct keeps each as a double.
//! - **A pane's content** is panes.proto's PaneContent and its changes PaneEdits (`edit`, TYPES-9). A `set` from a node
//!   on the typed protocol has blocks.proto's blocks and is written back so; one from before it has today's block
//!   dicts, read one way: text and heading typed, every other kind kept whole as a Custom block (its type, and its
//!   fields as a Struct). Core's typed/blocks.py types more families (a Chart where the node keeps Custom), which
//!   matters only before the switch: from then the node never converts today's block dicts, since extensions hand it
//!   Blocks already (pane.set typed, TYPES-9).
//! - **An event** is core's to make (from its EventOut), one way: [`today`] writes none.
#![cfg_attr(not(test), allow(dead_code))] // until the switch (TYPES-12) sends and reads them

use base64::alphabet;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use serde_json::{json, Map, Value};

use buffa_types::google::protobuf::{value::Kind as PbKind, Any, Duration, ListValue, Struct, Timestamp};

use crate::proto::{Call, Command, Extension, Hello, Incoming, Update};
use crate::types::pointman::v1::{self as pb, block, frame, node_offer, pane_ctl_frame, pane_frame, term_ctl_frame};

type Obj = Map<String, Value>;
type PbValue = buffa_types::google::protobuf::Value;

/// Base64 as Python's b64decode(validate=True) reads it: padded, nothing outside the alphabet.
const B64: GeneralPurpose =
    GeneralPurpose::new(&alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true));
/// What a Custom block's fields are packed as.
const STRUCT_URL: &str = "type.googleapis.com/google.protobuf.Struct";
/// A Timestamp's range: years 1 to 9999.
const SECONDS: std::ops::RangeInclusive<i64> = -62_135_596_800..=253_402_300_799;

macro_rules! id {
    ($ty:ident, $value:expr) => {
        pb::$ty { value: $value, ..Default::default() }
    };
}

// ---------------------------------------------------------------- small parts, both ways

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// A whole number (never 2.0, never true) that fits `T`.
fn int<T: TryFrom<i128>>(v: &Value) -> Option<T> {
    let n = v.as_i64().map(i128::from).or_else(|| v.as_u64().map(i128::from))?;
    T::try_from(n).ok()
}

fn boolean(v: &Value) -> Option<bool> {
    v.as_bool()
}

/// Python's `d.get(k) is not None`.
fn given<'a>(d: &'a Obj, k: &str) -> Option<&'a Value> {
    d.get(k).filter(|v| !v.is_null())
}

/// Python's truth: null, false, 0, "", [] and {} are false, so `d.get(k) or default` takes the default for them.
fn falsy(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// `d.get(k) or default` where it must be text.
fn text_or(d: &Obj, k: &str, default: &str) -> Option<String> {
    match d.get(k) {
        Some(v) if !falsy(v) => text(v),
        _ => Some(default.to_string()),
    }
}

/// `d.get(k) or []`, which must be a list.
fn list<'a>(d: &'a Obj, k: &str) -> Option<&'a [Value]> {
    match d.get(k) {
        Some(v) if !falsy(v) => v.as_array().map(Vec::as_slice),
        _ => Some(&[]),
    }
}

fn texts(d: &Obj, k: &str) -> Option<Vec<String>> {
    list(d, k)?.iter().map(text).collect()
}

fn pb_value(v: &Value) -> PbValue {
    match v {
        Value::Null => PbValue::null(),
        Value::Bool(b) => PbValue::from(*b),
        Value::Number(n) => PbValue::from(n.as_f64().unwrap_or_default()),
        Value::String(s) => PbValue::from(s.as_str()),
        Value::Array(a) => PbValue::from(ListValue { values: a.iter().map(pb_value).collect(), ..Default::default() }),
        Value::Object(o) => PbValue::from(pb_struct(o)),
    }
}

fn pb_struct(o: &Obj) -> Struct {
    Struct { fields: o.iter().map(|(k, v)| (k.clone(), pb_value(v))).collect(), ..Default::default() }
}

/// An object as a Struct; anything else isn't one.
fn object(v: &Value) -> Option<Struct> {
    v.as_object().map(pb_struct)
}

/// A command's params as its kind's message (jobs.proto's JobParams, through jobparams.rs): none is `{}`, and what
/// isn't an object isn't a command's.
fn job_params(kind: &str, v: Option<&Value>) -> Option<pb::JobParams> {
    match v {
        Some(v) if !falsy(v) => crate::jobparams::params_pb(kind, v.as_object().map(|_| v)?).ok(),
        _ => crate::jobparams::params_pb(kind, &json!({})).ok(),
    }
}

/// A number as JSON: an integer when it's whole (a Struct keeps every number as a double).
fn whole(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_992.0 {
        Value::from(n as i64)
    } else {
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

/// A Value as plain JSON, whole numbers as integers; unset is null.
fn plain(v: &PbValue) -> Value {
    match &v.kind {
        None | Some(PbKind::NullValue(_)) => Value::Null,
        Some(PbKind::NumberValue(n)) => whole(*n),
        Some(PbKind::StringValue(s)) => Value::from(s.as_str()),
        Some(PbKind::BoolValue(b)) => Value::from(*b),
        Some(PbKind::StructValue(s)) => plain_struct(s),
        Some(PbKind::ListValue(l)) => Value::Array(l.values.iter().map(plain).collect()),
    }
}

/// Plain JSON with its whole numbers as integers: a Struct or Value inside a message keeps each as a double.
fn ints(v: Value) -> Value {
    match v {
        Value::Number(n) => n.as_f64().filter(|_| n.is_f64()).map_or(Value::Number(n), whole),
        Value::Array(a) => Value::Array(a.into_iter().map(ints).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, ints(v))).collect()),
        v => v,
    }
}

/// A set's blocks as blocks.proto's JSON, not today's block dicts: none says its `type` (core's panes.typed).
fn typed_blocks(blocks: &[Value]) -> bool {
    !blocks.is_empty() && blocks.iter().all(|b| b.as_object().is_some_and(|o| !o.contains_key("type")))
}

/// A Struct as a JSON object, its keys in order.
fn plain_struct(s: &Struct) -> Value {
    let mut keys: Vec<&String> = s.fields.keys().collect();
    keys.sort();
    Value::Object(keys.into_iter().map(|k| (k.clone(), plain(&s.fields[k]))).collect())
}

/// Unix seconds (a float from core's database, or whole seconds) as seconds and nanos, to the nanosecond: a double
/// this size is 238 ns apart, so the way back is the same double.
fn split(v: f64) -> Option<(i64, i32)> {
    let floor = v.floor();
    let mut nanos = ((v - floor) * 1e9).round_ties_even() as i32;
    let mut seconds = floor as i64;
    if nanos == 1_000_000_000 {
        (seconds, nanos) = (seconds + 1, 0);
    }
    SECONDS.contains(&seconds).then_some((seconds, nanos))
}

fn time(v: &Value) -> Option<Timestamp> {
    stamp(v.as_f64()?)
}

fn stamp(at: f64) -> Option<Timestamp> {
    let (seconds, nanos) = split(at)?;
    Some(Timestamp { seconds, nanos, ..Default::default() })
}

/// Whole unix seconds (a driver's or a control's `until`).
fn time_secs(v: &Value) -> Option<Timestamp> {
    let seconds: i64 = int(v)?;
    SECONDS.contains(&seconds).then(|| Timestamp { seconds, ..Default::default() })
}

/// A time as /v1 writes them (2026-10-24T05:02:00.123Z), as a Timestamp: a pane's `as_of`.
fn iso(v: &Value) -> Option<Timestamp> {
    v.as_str()?; // RFC 3339, to the nanosecond: never through a float, which would lose the last millisecond
    serde_json::from_value(v.clone()).ok()
}

/// As /v1 writes a time (panes.iso): to the millisecond, in UTC.
fn iso_out(t: &Timestamp) -> Value {
    let (days, secs) = (t.seconds.div_euclid(86_400), t.seconds.rem_euclid(86_400));
    let (y, m, d) = crate::cli::profile::civil(days);
    Value::from(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        t.nanos / 1_000_000
    ))
}

fn time_out(t: &Timestamp) -> Value {
    Value::from(t.seconds as f64 + f64::from(t.nanos) / 1e9)
}

fn duration(v: &Value) -> Option<Duration> {
    seconds(v.as_f64()?)
}

fn seconds(v: f64) -> Option<Duration> {
    let (seconds, nanos) = split(v)?;
    Some(Duration { seconds, nanos, ..Default::default() })
}

/// Seconds, whole ones as an integer.
fn duration_out(d: &Duration) -> Value {
    if d.nanos == 0 {
        Value::from(d.seconds)
    } else {
        Value::from(d.seconds as f64 + f64::from(d.nanos) / 1e9)
    }
}

fn bytes(v: &Value) -> Option<Vec<u8>> {
    B64.decode(v.as_str()?).ok()
}

fn handle(v: &Value) -> Option<pb::MemberRef> {
    v.as_str().map(handle_of)
}

fn handle_of(h: &str) -> pb::MemberRef {
    pb::MemberRef { kind: Some(pb::member_ref::Kind::Handle(h.into())), ..Default::default() }
}

/// A MemberRef's handle: "" when it names a member by id.
fn handle_out(m: &pb::MemberRef) -> Value {
    match &m.kind {
        Some(pb::member_ref::Kind::Handle(h)) => Value::from(h.as_str()),
        _ => Value::from(""),
    }
}

/// A job's number, from its JobId (`job_412`).
fn job_number(id: &pb::JobId) -> Option<Value> {
    let n: i64 = id.value.strip_prefix("job_").unwrap_or(&id.value).parse().ok()?;
    Some(Value::from(n))
}

fn job(v: &Value) -> Option<pb::JobId> {
    Some(id!(JobId, format!("job_{}", int::<i128>(v)?)))
}

fn direct(v: &Value) -> Option<pb::DirectPath> {
    let v = v.as_object()?;
    let mut out = pb::DirectPath { addrs: texts(v, "addrs")?, ..Default::default() };
    if let Some(p) = given(v, "port") {
        out.port = Some(int(p)?);
    }
    if let Some(x) = given(v, "iroh") {
        out.iroh = Some(text(x)?);
    }
    if let Some(x) = given(v, "relay") {
        out.relay = Some(text(x)?);
    }
    Some(out)
}

/// As terminals.rs and core pass it on: the listener as port and addrs, or neither.
fn direct_out(d: &pb::DirectPath) -> Value {
    let mut out = Obj::new();
    if let Some(port) = d.port {
        out.insert("port".into(), port.into());
        out.insert("addrs".into(), d.addrs.clone().into());
    }
    if let Some(iroh) = &d.iroh {
        out.insert("iroh".into(), iroh.as_str().into());
    }
    if let Some(relay) = &d.relay {
        out.insert("relay".into(), relay.as_str().into());
    }
    Value::Object(out)
}

/// `if d.get(k) is not None: f(it)`: Some(None) when it isn't given, None when it is but isn't one.
fn maybe<T>(d: &Obj, k: &str, f: impl FnOnce(&Value) -> Option<T>) -> Option<Option<T>> {
    match given(d, k) {
        None => Some(None),
        Some(v) => f(v).map(Some),
    }
}

fn insert_some<T: Into<Value>>(out: &mut Obj, k: &str, v: Option<T>) {
    if let Some(v) = v {
        out.insert(k.into(), v.into());
    }
}

// ---------------------------------------------------------------- the way in

/// One of today's frames as a Frame; None for a kind or an op this side doesn't know, or one that isn't one (a field
/// of the wrong type). An event frame is core's to make: never from today's.
pub fn typed(v: &Value) -> Option<pb::Frame> {
    let d = v.as_object()?;
    let kind: frame::Kind = match d.get("t")?.as_str()? {
        "hello" => hello(d)?,
        "welcome" => welcome(d)?,
        "call" => call(d)?.into(),
        "reply" => reply(d)?.into(),
        "command" => command(d)?.into(),
        "cancel" => pb::CancelFrame { id: job(d.get("id")?)?.into(), ..Default::default() }.into(),
        "update" => pb::UpdateFrame { offer: offer(d)?.into(), ..Default::default() }.into(),
        "error" => pb::ErrorFrame { message: text(d.get("error")?)?, ..Default::default() }.into(),
        "config" => config(v)?.into(),
        "themes" => themes(v)?.into(),
        "gap" => pb::GapFrame { cursor: id!(EventId, text(d.get("cursor")?)?).into(), ..Default::default() }.into(),
        "term" => term(v)?.into(),
        "term_ctl" => term_ctl(v)?.into(),
        "pane" => pane(v)?.into(),
        "pane_ctl" => pane_ctl(v)?.into(),
        "panes_held" => pb::PanesHeldFrame {
            ids: texts(d, "ids")?.into_iter().map(|i| id!(PaneId, i)).collect(),
            ..Default::default()
        }
        .into(),
        _ => return None,
    };
    Some(pb::Frame { kind: Some(kind), ..Default::default() })
}

fn offer(d: &Obj) -> Option<pb::NodeOffer> {
    let mut out = pb::NodeOffer { kinds: texts(d, "kinds")?, ..Default::default() };
    for e in list(d, "extensions")? {
        let e = e.as_object()?;
        let mut x = node_offer::Extension { id: id!(ExtensionId, text(e.get("id")?)?).into(), ..Default::default() };
        if let Some(v) = given(e, "version") {
            x.version = text(v)?;
        }
        if let Some(v) = given(e, "state") {
            x.state = text(v)?;
        }
        for t in list(e, "today")? {
            let t = t.as_object()?;
            x.today.push(node_offer::Section {
                id: text(t.get("id")?)?,
                title: text(t.get("title")?)?,
                pane: text(t.get("pane")?)?,
                target: t.get("target").map_or(Some(Struct::default()), object)?.into(),
                ..Default::default()
            });
        }
        out.extensions.push(x);
    }
    for c in list(d, "clients")? {
        let c = c.as_object()?;
        out.clients.push(node_offer::Client {
            id: text(c.get("id")?)?,
            version: text_or(c, "version", "")?,
            how: text_or(c, "how", "")?,
            ..Default::default()
        });
    }
    Some(out)
}

fn hello(d: &Obj) -> Option<frame::Kind> {
    let protocol = int(d.get("protocol")?)?;
    if d.get("kind").and_then(Value::as_str) == Some("app") {
        let mut h = pb::AppHelloFrame {
            protocol,
            app: text_or(d, "app", "")?,
            version: text_or(d, "version", "")?,
            ..Default::default()
        };
        if let Some(v) = given(d, "after") {
            h.after = id!(EventId, text(v)?).into();
        }
        return Some(h.into());
    }
    let mut h = pb::NodeHelloFrame {
        protocol,
        node: text_or(d, "node", "")?,
        version: text_or(d, "version", "")?,
        offer: offer(d)?.into(),
        ..Default::default()
    };
    if let Some(v) = given(d, "machine") {
        h.machine = id!(MachineId, text(v)?).into();
    }
    Some(h.into())
}

fn welcome(d: &Obj) -> Option<frame::Kind> {
    let protocol = int(d.get("protocol")?)?;
    let core = text(d.get("core")?)?;
    let ping = duration(d.get("ping")?)?.into();
    if d.contains_key("app") {
        return Some(
            pb::AppWelcomeFrame {
                protocol,
                core,
                app: text(d.get("app")?)?,
                cursor: id!(EventId, text(d.get("cursor")?)?).into(),
                ping,
                keeps_shells: d.get("keeps_shells").map_or(Some(false), boolean)?,
                ..Default::default()
            }
            .into(),
        );
    }
    let mut w = pb::NodeWelcomeFrame { protocol, core, node: text(d.get("node")?)?, ping, ..Default::default() };
    if let Some(v) = given(d, "pane_resume") {
        w.pane_resume = duration(v)?.into();
    }
    if let Some(v) = given(d, "term_resume") {
        w.term_resume = duration(v)?.into();
    }
    Some(w.into())
}

fn call(d: &Obj) -> Option<pb::CallFrame> {
    let headers = match d.get("headers") {
        Some(v) if !falsy(v) => {
            v.as_object()?.iter().map(|(k, v)| Some((k.clone(), text(v)?))).collect::<Option<_>>()?
        }
        _ => Default::default(),
    };
    let mut c = pb::CallFrame {
        id: int(d.get("id")?)?,
        method: text_or(d, "method", "GET")?,
        path: text(d.get("path")?)?,
        headers,
        ..Default::default()
    };
    if let Some(v) = given(d, "query") {
        c.query = object(v)?.into();
    }
    if let Some(v) = given(d, "body") {
        c.body = Some(v.to_string()); // JSON text, as the node's serde_json writes it (core's json.dumps alike)
    }
    Some(c)
}

fn reply(d: &Obj) -> Option<pb::ReplyFrame> {
    let mut r = pb::ReplyFrame { id: int(d.get("id")?)?, status: int(d.get("status")?)?, ..Default::default() };
    if let Some(v) = given(d, "body") {
        r.body = Some(v.to_string());
    }
    Some(r)
}

fn command(d: &Obj) -> Option<pb::CommandFrame> {
    let kind = text(d.get("kind")?)?;
    let params = job_params(&kind, d.get("params"))?;
    let mut c = pb::CommandFrame { id: job(d.get("id")?)?.into(), kind, params: params.into(), ..Default::default() };
    if let Some(v) = given(d, "machine") {
        c.machine = id!(MachineId, text(v)?).into();
    }
    if let Some(v) = given(d, "created_at") {
        c.created_at = time(v)?.into();
    }
    if let Some(v) = given(d, "created_by") {
        c.created_by = handle(v)?.into();
    }
    Some(c)
}

/// A config frame (stream.rs matches it as JSON): the settings' new version.
pub fn config(v: &Value) -> Option<pb::ConfigFrame> {
    Some(pb::ConfigFrame { version: int(v.get("version")?)?, ..Default::default() })
}

/// A themes frame (stream.rs matches it as JSON).
pub fn themes(v: &Value) -> Option<pb::ThemesFrame> {
    Some(pb::ThemesFrame { version: int(v.get("version")?)?, ..Default::default() })
}

/// A terminal's bytes (terminals.rs reads and writes them as JSON).
pub fn term(v: &Value) -> Option<pb::TermFrame> {
    let d = v.as_object()?;
    Some(pb::TermFrame {
        id: id!(TerminalId, text(d.get("id")?)?).into(),
        seq: int(d.get("seq")?)?,
        data: bytes(d.get("data")?)?,
        ..Default::default()
    })
}

/// A terminal's control (terminals.rs reads and writes them as JSON); None for an op this side doesn't know.
pub fn term_ctl(v: &Value) -> Option<pb::TermCtlFrame> {
    use term_ctl_frame as tc;
    let d = v.as_object()?;
    let mut out = pb::TermCtlFrame::default();
    if let Some(v) = given(d, "id") {
        out.id = id!(TerminalId, text(v)?).into();
    }
    let op: tc::Op = match d.get("op").and_then(Value::as_str)? {
        "resize" => tc::Resize { cols: int(d.get("cols")?)?, rows: int(d.get("rows")?)?, ..Default::default() }.into(),
        "keys" => tc::Keys { on: boolean(d.get("on")?)?, ..Default::default() }.into(),
        "close" => tc::Close { reason: text_or(d, "reason", "")?, ..Default::default() }.into(),
        "reattach" => tc::Reattach::default().into(),
        "opened" => {
            let mut o = tc::Opened::default();
            if let Some(v) = given(d, "cols") {
                o.cols = int(v)?;
            }
            if let Some(v) = given(d, "rows") {
                o.rows = int(v)?;
            }
            if let Some(v) = given(d, "direct") {
                o.direct = direct(v)?.into();
            }
            o.into()
        }
        "closed" => {
            let mut c = tc::Closed { reason: text_or(d, "reason", "")?, ..Default::default() };
            if let Some(v) = given(d, "bytes_up") {
                c.bytes_up = Some(int(v)?);
            }
            if let Some(v) = given(d, "bytes_down") {
                c.bytes_down = Some(int(v)?);
            }
            c.into()
        }
        "direct" => {
            let mut x = tc::Direct::default();
            if let Some(v) = given(d, "on") {
                x.on = Some(boolean(v)?);
            }
            if let Some(v) = given(d, "direct") {
                x.direct = direct(v)?.into();
            }
            x.into()
        }
        "driver" => {
            let mut x = tc::Driver::default();
            if let Some(v) = given(d, "handle") {
                x.agent = handle(v)?.into();
                x.until = time_secs(d.get("until")?)?.into();
                x.mode = mode(d.get("mode")?)?.into();
            }
            x.into()
        }
        "resumed" => {
            let mut x = tc::Resumed { epoch: int(d.get("epoch")?)?, ..Default::default() };
            if let Some(v) = given(d, "screen") {
                x.screen = Some(boolean(v)?);
            }
            x.into()
        }
        "resume" => {
            let mut x = tc::Resume::default();
            // one that isn't a claim is passed over, as core passes it over
            let claim = |c: &Value| {
                let c = c.as_object()?;
                Some(tc::resume::Claim {
                    id: id!(TerminalId, text(c.get("id")?)?).into(),
                    epoch: int(c.get("epoch")?)?,
                    ..Default::default()
                })
            };
            x.terminals.extend(list(d, "terminals")?.iter().filter_map(claim));
            x.into()
        }
        "away" => tc::Away::default().into(),
        _ => return None,
    };
    out.op = Some(op);
    Some(out)
}

fn mode(v: &Value) -> Option<pb::terminal::DriverMode> {
    match v.as_str()? {
        "read" => Some(pb::terminal::DriverMode::DRIVER_MODE_READ),
        "type" => Some(pb::terminal::DriverMode::DRIVER_MODE_TYPE),
        _ => None,
    }
}

fn pane_format(v: &Value) -> Option<pb::PaneFormat> {
    Some(match v.as_str()? {
        "blocks" => pb::PaneFormat::PANE_FORMAT_BLOCKS,
        "board" => pb::PaneFormat::PANE_FORMAT_BOARD,
        "page" => pb::PaneFormat::PANE_FORMAT_PAGE,
        "video" => pb::PaneFormat::PANE_FORMAT_VIDEO,
        "call" => pb::PaneFormat::PANE_FORMAT_CALL,
        _ => return None,
    })
}

/// A pane's content or input (the panes read and write them as JSON); None for an op this side doesn't know.
pub fn pane(v: &Value) -> Option<pb::PaneFrame> {
    use pane_frame as p;
    let d = v.as_object()?;
    let mut out =
        pb::PaneFrame { id: id!(PaneId, text(d.get("id")?)?).into(), seq: int(d.get("seq")?)?, ..Default::default() };
    let op: p::Op = match d.get("op").and_then(Value::as_str)? {
        "set" => {
            let mut s = pb::PaneContent::default();
            match d.get("board") {
                Some(board) => s.board = object(board)?.into(),
                None => {
                    let blocks = d.get("blocks")?.as_array()?;
                    s.blocks = if typed_blocks(blocks) {
                        // a node on the typed protocol sends blocks.proto's (TYPES-9)
                        blocks.iter().map(|b| serde_json::from_value(b.clone()).ok()).collect::<Option<_>>()?
                    } else {
                        blocks.iter().map(block_pb).collect::<Option<_>>()?
                    };
                }
            }
            s.into()
        }
        "edit" => {
            let edits = d.get("edits")?.as_array()?;
            let edits = edits
                .iter()
                .map(|e| e.as_object().and_then(|_| serde_json::from_value::<pb::PaneEdit>(e.clone()).ok()))
                .collect::<Option<_>>()?;
            p::Edit { edits, ..Default::default() }.into()
        }
        "patch" => {
            let mut x = p::Patch::default();
            for o in d.get("patch")?.as_array()? {
                let o = o.as_object()?;
                let mut op =
                    p::patch::Op { op: text(o.get("op")?)?, path: text(o.get("path")?)?, ..Default::default() };
                if let Some(v) = o.get("value") {
                    op.value = pb_value(v).into();
                }
                x.ops.push(op);
            }
            x.into()
        }
        "input" => {
            let event = d.get("event")?.as_object()?;
            let fields: Obj = event.iter().filter(|(k, _)| *k != "kind").map(|(k, v)| (k.clone(), v.clone())).collect();
            pb::PaneInput { kind: text(event.get("kind")?)?, fields: pb_struct(&fields).into(), ..Default::default() }
                .into()
        }
        "refused" => {
            p::Refused { input: int(d.get("input")?)?, reason: text_or(d, "reason", "")?, ..Default::default() }.into()
        }
        "file" => p::File {
            req: int(d.get("req")?)?,
            path: text(d.get("path")?)?,
            status: int(d.get("status")?)?,
            content_type: text(d.get("type")?)?,
            data: bytes(d.get("data")?)?,
            part: d.get("part").map_or(Some(0), int)?,
            more: !d.get("last").map_or(Some(true), boolean)?,
            ..Default::default()
        }
        .into(),
        _ => return None,
    };
    out.op = Some(op);
    Some(out)
}

fn audio(v: &Value) -> Option<pane_ctl_frame::opened::Audio> {
    Some(pane_ctl_frame::opened::Audio {
        codec: text(v.get("codec")?)?,
        rate: int(v.get("rate")?)?,
        channels: int(v.get("channels")?)?,
        ..Default::default()
    })
}

/// A pane's control (the panes read and write them as JSON); None for an op this side doesn't know.
pub fn pane_ctl(v: &Value) -> Option<pb::PaneCtlFrame> {
    use pane_ctl_frame as pc;
    let d = v.as_object()?;
    let mut out = pb::PaneCtlFrame::default();
    if let Some(v) = given(d, "id") {
        out.id = id!(PaneId, text(v)?).into();
    }
    let op: pc::Op = match d.get("op").and_then(Value::as_str)? {
        "opened" => {
            let mut o = pc::Opened {
                format: pane_format(d.get("format")?)?.into(),
                title: text_or(d, "title", "")?,
                ..Default::default()
            };
            if let Some(v) = given(d, "path") {
                o.path = Some(text(v)?);
            }
            if let Some(v) = given(d, "video") {
                let mut video = pc::opened::Video {
                    codec: text(v.get("codec")?)?,
                    width: int(v.get("width")?)?,
                    height: int(v.get("height")?)?,
                    fps: v.get("fps")?.as_f64()?,
                    ..Default::default()
                };
                if let Some(a) = v.get("audio").filter(|a| !a.is_null()) {
                    video.audio = audio(a)?.into();
                }
                o.video = video.into();
            }
            if let Some(v) = given(d, "call") {
                o.call = pc::opened::Call {
                    down: audio(v.get("down")?)?.into(),
                    up: audio(v.get("up")?)?.into(),
                    ..Default::default()
                }
                .into();
            }
            if let Some(v) = given(d, "direct") {
                o.direct = direct(v)?.into();
            }
            o.into()
        }
        "title" => pc::Title { title: text_or(d, "title", "")?, ..Default::default() }.into(),
        "context" => {
            let empty = Obj::new();
            let c = match d.get("context") {
                Some(v) if !falsy(v) => v.as_object()?,
                _ => &empty,
            };
            let mut ctx = pb::PaneContext::default();
            if let Some(v) = given(c, "thread") {
                ctx.thread = id!(ThreadId, text(v)?).into();
            }
            if let Some(v) = given(c, "post") {
                ctx.post = id!(PostId, text(v)?).into();
            }
            if let Some(v) = given(c, "file") {
                ctx.file = id!(FileId, text(v)?).into();
            }
            if let Some(v) = given(c, "item") {
                ctx.item = Some(text(v)?);
            }
            if let Some(v) = given(c, "agent") {
                ctx.agent = handle(v)?.into();
            }
            if let Some(v) = given(c, "path") {
                ctx.path = Some(text(v)?);
            }
            if let Some(v) = given(c, "line") {
                ctx.line = Some(int(v)?);
            }
            if let Some(v) = given(c, "end") {
                ctx.end = Some(int(v)?);
            }
            pc::Context { context: ctx.into(), ..Default::default() }.into()
        }
        "resend" => pc::Resend::default().into(),
        "get" => pc::Get { path: text(d.get("path")?)?, req: int(d.get("req")?)?, ..Default::default() }.into(),
        "close" => pc::Close { reason: text_or(d, "reason", "")?, ..Default::default() }.into(),
        "closed" => {
            let mut c = pc::Closed { reason: text_or(d, "reason", "")?, ..Default::default() };
            if let Some(v) = given(d, "bytes_down") {
                c.bytes_down = Some(int(v)?);
            }
            if let Some(v) = given(d, "bytes_up") {
                c.bytes_up = Some(int(v)?);
            }
            if let Some(v) = given(d, "as_of") {
                c.as_of = iso(v)?.into();
            }
            c.into()
        }
        "direct" => {
            let mut x = pc::Direct::default();
            if let Some(v) = given(d, "on") {
                x.on = Some(boolean(v)?);
            }
            if let Some(v) = given(d, "direct") {
                x.direct = direct(v)?.into();
            }
            x.into()
        }
        "controlled" => {
            let mut x = pc::Controlled::default();
            if let Some(v) = given(d, "until") {
                x.until = time_secs(v)?.into();
            }
            if let Some(by) = given(d, "by") {
                x.by = pc::controlled::Controller {
                    person: handle(by.get("person")?)?.into(),
                    device: text(by.get("device")?)?,
                    ..Default::default()
                }
                .into();
            }
            if let Some(v) = d.get("reason").filter(|v| !falsy(v)) {
                x.reason = Some(text(v)?);
            }
            x.into()
        }
        "control" => {
            let mut x = pc::Control::default();
            if let Some(s) = given(d, "signed") {
                x.signed = pb::Signed {
                    device: text(s.get("device")?)?,
                    payload: text(s.get("payload")?)?,
                    signature: text(s.get("signature")?)?,
                    ..Default::default()
                }
                .into();
            }
            x.into()
        }
        "resume" => {
            let mut x = pc::Resume::default();
            // one that isn't a claim is passed over, as core passes it over
            let claim = |c: &Value| {
                let c = c.as_object()?;
                let target = match c.get("target") {
                    Some(v) if !falsy(v) => object(v)?,
                    _ => Struct::default(),
                };
                Some(pc::resume::Claim {
                    id: id!(PaneId, text(c.get("id")?)?).into(),
                    extension: id!(ExtensionId, text(c.get("extension")?)?).into(),
                    open: text(c.get("open")?)?,
                    target: target.into(),
                    person: handle(c.get("person")?)?.into(),
                    up: maybe(c, "up", int)?,
                    ..Default::default()
                })
            };
            x.panes.extend(list(d, "panes")?.iter().filter_map(claim));
            x.into()
        }
        _ => return None,
    };
    out.op = Some(op);
    Some(out)
}

// ---------------------------------------------------------------- blocks: text and heading, else Custom

/// One of today's blocks as a Block: text and heading as Text when that holds all of it, else Custom, whole. None:
/// not a block (not an object).
fn block_pb(v: &Value) -> Option<pb::Block> {
    let d = v.as_object()?;
    if let Some(b) = text_block(d).filter(|b| block_dict(b).is_some_and(|back| same(Some(&back), Some(v), None))) {
        return Some(b);
    }
    Some(custom(d))
}

fn named(d: &Obj) -> pb::Block {
    pb::Block { name: d.get("id").and_then(Value::as_str).map(str::to_string), ..Default::default() }
}

fn text_block(d: &Obj) -> Option<pb::Block> {
    let t = match d.get("type")?.as_str()? {
        "text" => pb::Text { markdown: text(d.get("markdown")?)?, ..Default::default() },
        "heading" => {
            let mut heading = pb::text::Heading {
                level: match d.get("level") {
                    Some(v) if !falsy(v) => int(v)?,
                    _ => 0,
                },
                ..Default::default()
            };
            if let Some(v) = given(d, "subtitle") {
                heading.subtitle = Some(text(v)?);
            }
            pb::Text { markdown: text(d.get("text")?)?, heading: heading.into(), ..Default::default() }
        }
        _ => return None,
    };
    Some(pb::Block { family: Some(t.into()), ..named(d) })
}

/// A block kept as it came: its type, and the rest of its fields as a Struct.
fn custom(d: &Obj) -> pb::Block {
    let rest: Obj = d.iter().filter(|(k, _)| *k != "type" && *k != "id").map(|(k, v)| (k.clone(), v.clone())).collect();
    let kind = match d.get("type") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !falsy(v) => v.to_string(),
        _ => String::new(),
    };
    let c = pb::Custom { r#type: kind, value: Any::pack(&pb_struct(&rest), STRUCT_URL).into(), ..Default::default() };
    pb::Block { family: Some(c.into()), ..named(d) }
}

/// A Block as today's block dict; None for a family the node doesn't write (core's typed/blocks.py writes them all).
fn block_dict(b: &pb::Block) -> Option<Value> {
    let mut out = Obj::new();
    let put = |out: &mut Obj, kind: &str| {
        out.insert("type".into(), kind.into());
        insert_some(out, "id", b.name.as_deref());
    };
    match b.family.as_ref()? {
        block::Family::Custom(c) => {
            // as Python's Unpack takes it: by the type's name, whatever the URL's host
            let any = c.value.as_option()?;
            if any.type_url.rsplit('/').next() != STRUCT_URL.rsplit('/').next() {
                return None;
            }
            let rest: Struct = any.unpack_unchecked().ok()?;
            put(&mut out, &c.r#type);
            if let Value::Object(fields) = plain_struct(&rest) {
                out.extend(fields);
            }
        }
        block::Family::Text(t) => match t.heading.as_option() {
            Some(h) => {
                put(&mut out, "heading");
                out.insert("text".into(), t.markdown.as_str().into());
                insert_some(&mut out, "level", (h.level != 0).then_some(h.level));
                insert_some(&mut out, "subtitle", h.subtitle.as_deref());
            }
            None => {
                put(&mut out, "text");
                out.insert("markdown".into(), t.markdown.as_str().into());
            }
        },
        _ => return None,
    }
    Some(Value::Object(out))
}

fn empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => a.is_empty(),
        Some(Value::Object(o)) => o.is_empty(),
        _ => false,
    }
}

/// a and b say the same to the apps, as typed/blocks.py's same(): missing, null and empty alike, numbers by value, a
/// focus of one mark as a list of it.
fn same(a: Option<&Value>, b: Option<&Value>, key: Option<&str>) -> bool {
    if key == Some("focus") {
        let one = |v: Option<&Value>| match v {
            Some(Value::String(s)) => Some(Value::Array(vec![Value::from(s.as_str())])),
            other => other.cloned(),
        };
        return same(one(a).as_ref(), one(b).as_ref(), None);
    }
    match (a, b) {
        (Some(Value::Object(x)), Some(Value::Object(y))) => x
            .keys()
            .chain(y.keys())
            .filter(|k| !(empty(x.get(*k)) && empty(y.get(*k))))
            .all(|k| same(x.get(k), y.get(k), Some(k))),
        (Some(Value::Array(x)), Some(Value::Array(y))) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(Some(x), Some(y), key))
        }
        (Some(Value::Bool(_)), _) | (_, Some(Value::Bool(_))) => a == b,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        _ => a.unwrap_or(&Value::Null) == b.unwrap_or(&Value::Null) && empty(a) == empty(b),
    }
}

// ---------------------------------------------------------------- the way out

/// A Frame as today's frame, its fields as today's senders write them; None for a kind or an op this side doesn't
/// know, for one it can't write (a block family the node doesn't, an id that isn't one), and for an event.
pub fn today(f: &pb::Frame) -> Option<Value> {
    use frame::Kind as K;
    Some(match f.kind.as_ref()? {
        K::NodeHello(h) => {
            let mut out = json!({"t": "hello", "protocol": h.protocol, "node": h.node, "version": h.version});
            let o = out.as_object_mut()?;
            insert_some(o, "machine", h.machine.as_option().map(|m| m.value.as_str()));
            offer_out(&h.offer, o);
            out
        }
        K::AppHello(h) => {
            let mut out = json!({"t": "hello", "protocol": h.protocol, "kind": "app", "app": h.app,
                                 "version": h.version});
            insert_some(out.as_object_mut()?, "after", h.after.as_option().map(|a| a.value.as_str()));
            out
        }
        K::NodeWelcome(w) => {
            let mut out = json!({"t": "welcome", "protocol": w.protocol, "core": w.core, "node": w.node,
                                 "ping": duration_out(&w.ping)});
            let o = out.as_object_mut()?;
            insert_some(o, "pane_resume", w.pane_resume.as_option().map(duration_out));
            insert_some(o, "term_resume", w.term_resume.as_option().map(duration_out));
            out
        }
        K::AppWelcome(w) => json!({"t": "welcome", "protocol": w.protocol, "core": w.core, "app": w.app,
                                   "cursor": w.cursor.value, "ping": duration_out(&w.ping),
                                   "keeps_shells": w.keeps_shells}),
        // as proto.rs's Call writes it: query and headers always, body null when there's none
        K::Call(c) => json!({"t": "call", "id": c.id, "method": c.method, "path": c.path,
                             "query": c.query.as_option().map_or_else(|| json!({}), plain_struct),
                             "headers": c.headers.iter().collect::<std::collections::BTreeMap<_, _>>(),
                             "body": body_out(&c.body)?}),
        K::Reply(r) => json!({"t": "reply", "id": r.id, "status": r.status, "body": body_out(&r.body)?}),
        // as core's stream._command writes it: machine and created_by null when there's none
        K::Command(c) => json!({"t": "command", "id": job_number(&c.id)?, "kind": c.kind,
                                "params": crate::jobparams::params_value(&c.params),
                                "machine": c.machine.as_option().map(|m| m.value.as_str()),
                                "created_at": c.created_at.as_option().map(time_out),
                                "created_by": c.created_by.as_option().map(handle_out)}),
        K::Cancel(c) => json!({"t": "cancel", "id": job_number(&c.id)?}),
        K::Update(u) => {
            let mut out = json!({"t": "update"});
            offer_out(&u.offer, out.as_object_mut()?);
            out
        }
        K::Error(e) => json!({"t": "error", "error": e.message}),
        K::Config(c) => json!({"t": "config", "version": c.version}),
        K::Themes(c) => json!({"t": "themes", "version": c.version}),
        K::Gap(g) => json!({"t": "gap", "cursor": g.cursor.value}),
        K::Term(t) => json!({"t": "term", "id": t.id.value, "seq": t.seq, "data": B64.encode(&t.data)}),
        K::TermCtl(x) => term_ctl_out(x)?,
        K::Pane(x) => pane_out(x)?,
        K::PaneCtl(x) => pane_ctl_out(x)?,
        K::PanesHeld(p) => {
            json!({"t": "panes_held", "ids": p.ids.iter().map(|i| i.value.as_str()).collect::<Vec<_>>()})
        }
        K::Event(_) => return None,
    })
}

/// `{kinds?, extensions?}` as an offer (the socket's update line): what it holds, None when it isn't one.
pub(crate) fn offer_of(v: &Value) -> Option<pb::NodeOffer> {
    offer(v.as_object()?)
}

/// An offer's extensions as the stream and the socket write them.
pub(crate) fn extensions_out(extensions: &[node_offer::Extension]) -> Vec<Value> {
    extensions
        .iter()
        .map(|e| {
            let mut x = json!({"id": e.id.value, "version": e.version, "state": e.state});
            if !e.today.is_empty() {
                let today: Vec<Value> = e
                    .today
                    .iter()
                    .map(|t| json!({"id": t.id, "title": t.title, "pane": t.pane, "target": plain_struct(&t.target)}))
                    .collect();
                x["today"] = today.into();
            }
            x
        })
        .collect()
}

fn offer_out(o: &pb::NodeOffer, out: &mut Obj) {
    let extensions = extensions_out(&o.extensions);
    let clients: Vec<Value> =
        o.clients.iter().map(|c| json!({"id": c.id, "version": c.version, "how": c.how})).collect();
    out.insert("kinds".into(), o.kinds.clone().into());
    out.insert("extensions".into(), extensions.into());
    out.insert("clients".into(), clients.into());
}

fn term_ctl_out(f: &pb::TermCtlFrame) -> Option<Value> {
    use term_ctl_frame::Op;
    let op = f.op.as_ref()?;
    let mut out = Obj::new();
    out.insert("t".into(), "term_ctl".into());
    insert_some(&mut out, "id", f.id.as_option().map(|i| i.value.as_str()));
    let (word, fields) = match op {
        Op::Resize(x) => ("resize", json!({"cols": x.cols, "rows": x.rows})),
        Op::Keys(x) => ("keys", json!({"on": x.on})),
        Op::Close(x) => ("close", json!({"reason": x.reason})),
        Op::Reattach(_) => ("reattach", json!({})),
        Op::Opened(x) => {
            let mut o = Obj::new();
            insert_some(&mut o, "cols", (x.cols != 0).then_some(x.cols));
            insert_some(&mut o, "rows", (x.rows != 0).then_some(x.rows));
            insert_some(&mut o, "direct", x.direct.as_option().map(direct_out));
            ("opened", Value::Object(o))
        }
        Op::Closed(x) => {
            let mut o = Obj::new();
            o.insert("reason".into(), x.reason.as_str().into());
            insert_some(&mut o, "bytes_up", x.bytes_up);
            insert_some(&mut o, "bytes_down", x.bytes_down);
            ("closed", Value::Object(o))
        }
        Op::Direct(x) => {
            let mut o = Obj::new();
            insert_some(&mut o, "on", x.on);
            insert_some(&mut o, "direct", x.direct.as_option().map(direct_out));
            ("direct", Value::Object(o))
        }
        Op::Driver(x) => match x.agent.as_option() {
            Some(agent) => {
                let mode = match x.mode.as_known()? {
                    pb::terminal::DriverMode::DRIVER_MODE_READ => "read",
                    pb::terminal::DriverMode::DRIVER_MODE_TYPE => "type",
                    _ => return None,
                };
                ("driver", json!({"handle": handle_out(agent), "until": x.until.seconds, "mode": mode}))
            }
            None => ("driver", json!({"handle": null, "until": null, "mode": null})),
        },
        Op::Resumed(x) => {
            let mut o = Obj::new();
            o.insert("epoch".into(), x.epoch.into());
            insert_some(&mut o, "screen", x.screen);
            ("resumed", Value::Object(o))
        }
        Op::Resume(x) => {
            let terminals: Vec<Value> =
                x.terminals.iter().map(|c| json!({"id": c.id.value, "epoch": c.epoch})).collect();
            ("resume", json!({"terminals": terminals}))
        }
        Op::Away(_) => ("away", json!({})),
    };
    out.insert("op".into(), word.into());
    out.extend(fields.as_object()?.clone());
    Some(Value::Object(out))
}

fn pane_out(f: &pb::PaneFrame) -> Option<Value> {
    use pane_frame::Op;
    let mut out = Obj::new();
    out.insert("t".into(), "pane".into());
    out.insert("id".into(), f.id.value.as_str().into());
    out.insert("seq".into(), f.seq.into());
    let (word, fields) = match f.op.as_ref()? {
        Op::Set(x) => match x.board.as_option() {
            Some(board) => ("set", json!({"board": plain_struct(board)})),
            None => {
                // as the node sends them now: blocks.proto's, in their JSON
                let blocks: Vec<Value> =
                    x.blocks.iter().map(|b| serde_json::to_value(b).ok().map(ints)).collect::<Option<_>>()?;
                ("set", json!({"blocks": blocks}))
            }
        },
        Op::Edit(x) => {
            let edits: Vec<Value> =
                x.edits.iter().map(|e| serde_json::to_value(e).ok().map(ints)).collect::<Option<_>>()?;
            ("edit", json!({"edits": edits}))
        }
        Op::Patch(x) => {
            let ops: Vec<Value> = x
                .ops
                .iter()
                .map(|o| {
                    let mut op = json!({"op": o.op, "path": o.path});
                    if let Some(v) = o.value.as_option() {
                        op["value"] = plain(v);
                    }
                    op
                })
                .collect();
            ("patch", json!({"patch": ops}))
        }
        Op::Input(x) => {
            let mut event = Obj::new();
            event.insert("kind".into(), x.kind.as_str().into());
            if let Value::Object(fields) = plain_struct(&x.fields) {
                event.extend(fields);
            }
            ("input", json!({"event": event}))
        }
        Op::Refused(x) => ("refused", json!({"input": x.input, "reason": x.reason})),
        Op::File(x) => (
            "file",
            json!({"req": x.req, "path": x.path, "status": x.status, "type": x.content_type,
                                       "data": B64.encode(&x.data), "part": x.part, "last": !x.more}),
        ),
    };
    out.insert("op".into(), word.into());
    out.extend(fields.as_object()?.clone());
    Some(Value::Object(out))
}

fn audio_out(a: &pane_ctl_frame::opened::Audio) -> Value {
    json!({"codec": a.codec, "rate": a.rate, "channels": a.channels})
}

fn pane_ctl_out(f: &pb::PaneCtlFrame) -> Option<Value> {
    use pane_ctl_frame::Op;
    let op = f.op.as_ref()?;
    let mut out = Obj::new();
    out.insert("t".into(), "pane_ctl".into());
    insert_some(&mut out, "id", f.id.as_option().map(|i| i.value.as_str()));
    let mut o = Obj::new();
    let word = match op {
        Op::Opened(x) => {
            let format = match x.format.as_known()? {
                pb::PaneFormat::PANE_FORMAT_BLOCKS => "blocks",
                pb::PaneFormat::PANE_FORMAT_BOARD => "board",
                pb::PaneFormat::PANE_FORMAT_PAGE => "page",
                pb::PaneFormat::PANE_FORMAT_VIDEO => "video",
                pb::PaneFormat::PANE_FORMAT_CALL => "call",
                _ => return None,
            };
            o.insert("format".into(), format.into());
            insert_some(&mut o, "path", x.path.as_deref());
            if let Some(v) = x.video.as_option() {
                let mut video = json!({"codec": v.codec, "width": v.width, "height": v.height, "fps": whole(v.fps)});
                if let Some(a) = v.audio.as_option() {
                    video["audio"] = audio_out(a);
                }
                o.insert("video".into(), video);
            }
            if let Some(c) = x.call.as_option() {
                o.insert("call".into(), json!({"down": audio_out(&c.down), "up": audio_out(&c.up)}));
            }
            insert_some(&mut o, "direct", x.direct.as_option().map(direct_out));
            o.insert("title".into(), x.title.as_str().into());
            "opened"
        }
        Op::Title(x) => {
            o.insert("title".into(), x.title.as_str().into());
            "title"
        }
        Op::Context(x) => {
            let c = &x.context;
            let mut ctx = Obj::new();
            insert_some(&mut ctx, "thread", c.thread.as_option().map(|i| i.value.as_str()));
            insert_some(&mut ctx, "item", c.item.as_deref());
            insert_some(&mut ctx, "agent", c.agent.as_option().map(handle_out));
            insert_some(&mut ctx, "post", c.post.as_option().map(|i| i.value.as_str()));
            insert_some(&mut ctx, "file", c.file.as_option().map(|i| i.value.as_str()));
            insert_some(&mut ctx, "path", c.path.as_deref());
            insert_some(&mut ctx, "line", c.line);
            insert_some(&mut ctx, "end", c.end);
            o.insert("context".into(), Value::Object(ctx));
            "context"
        }
        Op::Resend(_) => "resend",
        Op::Get(x) => {
            o.insert("path".into(), x.path.as_str().into());
            o.insert("req".into(), x.req.into());
            "get"
        }
        Op::Close(x) => {
            o.insert("reason".into(), x.reason.as_str().into());
            "close"
        }
        Op::Closed(x) => {
            o.insert("reason".into(), x.reason.as_str().into());
            insert_some(&mut o, "bytes_down", x.bytes_down);
            insert_some(&mut o, "bytes_up", x.bytes_up);
            if let Some(t) = x.as_of.as_option() {
                o.insert("as_of".into(), iso_out(t));
            }
            "closed"
        }
        Op::Direct(x) => {
            insert_some(&mut o, "on", x.on);
            insert_some(&mut o, "direct", x.direct.as_option().map(direct_out));
            "direct"
        }
        Op::Controlled(x) => {
            o.insert("until".into(), x.until.as_option().map(|t| t.seconds).into());
            let by = x.by.as_option().map(|b| json!({"person": handle_out(&b.person), "device": b.device}));
            o.insert("by".into(), by.into());
            insert_some(&mut o, "reason", x.reason.as_deref());
            "controlled"
        }
        Op::Control(x) => {
            let signed = x
                .signed
                .as_option()
                .map(|s| json!({"device": s.device, "payload": s.payload, "signature": s.signature}));
            o.insert("signed".into(), signed.into());
            "control"
        }
        Op::Resume(x) => {
            let panes: Vec<Value> = x
                .panes
                .iter()
                .map(|c| {
                    let mut claim = json!({"id": c.id.value, "extension": c.extension.value, "open": c.open,
                                           "target": plain_struct(&c.target), "person": handle_out(&c.person)});
                    if let Some(up) = c.up {
                        claim["up"] = up.into();
                    }
                    claim
                })
                .collect();
            o.insert("panes".into(), panes.into());
            "resume"
        }
    };
    out.insert("op".into(), word.into());
    out.extend(o);
    Some(Value::Object(out))
}

// ---------------------------------------------------------------- the node's own frames, typed

fn offer_pb(kinds: &[String], extensions: &[Extension], clients: &[crate::clients::Installed]) -> pb::NodeOffer {
    pb::NodeOffer {
        kinds: kinds.to_vec(),
        extensions: extensions
            .iter()
            .map(|e| node_offer::Extension {
                id: id!(ExtensionId, e.id.clone()).into(),
                version: e.version.clone(),
                state: e.state.clone(),
                today: e
                    .today
                    .iter()
                    .map(|t| node_offer::Section {
                        id: t.id.clone(),
                        title: t.title.clone(),
                        pane: t.pane.clone(),
                        // the manifest's check keeps it a table (extensions/manifest.rs)
                        target: t.target.as_object().map(pb_struct).unwrap_or_default().into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            })
            .collect(),
        clients: clients
            .iter()
            .map(|c| node_offer::Client {
                id: c.id.clone(),
                version: c.version.clone(),
                how: c.how.clone(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

/// One frame of this kind (`frame(NodeHelloFrame::from(&hello))`).
pub fn frame(kind: impl Into<frame::Kind>) -> pb::Frame {
    pb::Frame { kind: Some(kind.into()), ..Default::default() }
}

impl From<&Hello<'_>> for pb::NodeHelloFrame {
    fn from(h: &Hello<'_>) -> Self {
        pb::NodeHelloFrame {
            protocol: h.protocol,
            node: h.node.into(),
            machine: id!(MachineId, h.machine.into()).into(),
            version: h.version.into(),
            offer: offer_pb(h.kinds, h.extensions, h.clients).into(),
            ..Default::default()
        }
    }
}

impl From<&Update<'_>> for pb::UpdateFrame {
    fn from(u: &Update<'_>) -> Self {
        pb::UpdateFrame { offer: offer_pb(u.kinds, u.extensions, u.clients).into(), ..Default::default() }
    }
}

/// A raw body as the frame's JSON text, byte for byte as it came: none when it's null.
fn raw_body(raw: Option<&serde_json::value::RawValue>) -> Option<String> {
    let text = raw?.get();
    (text.trim() != "null").then(|| text.to_string())
}

/// A frame's body (JSON text) as today's frame has it: null when there's none; None when it isn't JSON.
fn body_out(body: &Option<String>) -> Option<Value> {
    body.as_deref().map_or(Some(Value::Null), |t| serde_json::from_str(t).ok())
}

impl From<&Call<'_>> for pb::CallFrame {
    fn from(c: &Call<'_>) -> Self {
        pb::CallFrame {
            id: c.id,
            method: if c.method.is_empty() { "GET" } else { c.method }.into(),
            path: c.path.into(),
            query: pb_struct(c.query).into(),
            headers: c.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            body: raw_body(c.body),
            ..Default::default()
        }
    }
}

/// A job as stream.rs takes it from core, typed: what CommandFrame says.
impl From<&Command> for pb::CommandFrame {
    fn from(c: &Command) -> Self {
        pb::CommandFrame {
            id: id!(JobId, format!("job_{}", c.id)).into(),
            kind: c.kind.clone(),
            params: crate::jobparams::params_pb(&c.kind, &c.params).unwrap_or_default().into(),
            machine: c.machine.clone().map(|m| id!(MachineId, m)).into(),
            created_at: c.created_at.and_then(stamp).into(),
            created_by: c.created_by.as_deref().map(handle_of).into(),
            ..Default::default()
        }
    }
}

impl Incoming {
    /// What core sent, typed: a reply, command, cancel, (a node's) welcome or error; None for another kind, or one
    /// missing what it must say.
    pub fn typed(&self) -> Option<pb::Frame> {
        let kind: frame::Kind = match self.t.as_str() {
            "reply" => pb::ReplyFrame {
                id: u64::try_from(self.id?).ok()?,
                status: self.status?.into(),
                body: raw_body(self.body.as_deref()),
                ..Default::default()
            }
            .into(),
            "command" => {
                let params = job_params(self.kind.as_deref()?, self.params.as_ref())?;
                pb::CommandFrame {
                    id: id!(JobId, format!("job_{}", self.id?)).into(),
                    kind: self.kind.clone()?,
                    params: params.into(),
                    machine: self.machine.clone().map(|m| id!(MachineId, m)).into(),
                    created_at: match self.created_at {
                        Some(at) => Some(stamp(at)?),
                        None => None,
                    }
                    .into(),
                    created_by: self.created_by.as_deref().map(handle_of).into(),
                    ..Default::default()
                }
                .into()
            }
            "cancel" => {
                pb::CancelFrame { id: id!(JobId, format!("job_{}", self.id?)).into(), ..Default::default() }.into()
            }
            "welcome" => {
                let resume = |s: Option<f64>| match s {
                    Some(s) => seconds(s).map(Some),
                    None => Some(None),
                };
                pb::NodeWelcomeFrame {
                    protocol: self.protocol?,
                    core: self.core.clone()?,
                    node: self.node.clone()?,
                    ping: seconds(self.ping?)?.into(),
                    pane_resume: resume(self.pane_resume)?.into(),
                    term_resume: resume(self.term_resume)?.into(),
                    ..Default::default()
                }
                .into()
            }
            "error" => pb::ErrorFrame { message: self.error.clone()?, ..Default::default() }.into(),
            _ => return None,
        };
        Some(pb::Frame { kind: Some(kind), ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{allowed_headers, TodaySection, VERSION};
    use serde_json::value::RawValue;

    /// Every case in proto/fixtures/stream: (its file, the case).
    fn cases() -> Vec<(String, Value)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/stream");
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        let mut out = Vec::new();
        for path in files.into_iter().filter(|p| p.extension().is_some_and(|x| x == "json")) {
            let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            for case in file["frames"].as_array().unwrap() {
                out.push((name.clone(), case.clone()));
            }
        }
        out
    }

    fn case(file: &str, name: &str) -> Value {
        cases().into_iter().find(|(f, c)| f == file && c["name"] == name).map(|(_, c)| c).unwrap()
    }

    /// The same JSON, numbers by their value (Python writes a Struct's 3 as 3.0).
    fn alike(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| alike(x, y)),
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| alike(v, w)))
            }
            _ => a == b,
        }
    }

    fn frame_of(typed: &Value) -> pb::Frame {
        serde_json::from_value(typed.clone()).unwrap_or_else(|e| panic!("{typed} isn't a Frame: {e}"))
    }

    #[test]
    fn every_fixture_reads_and_writes_the_same() {
        let cases = cases();
        assert!(cases.len() >= 61, "{} cases in proto/fixtures/stream", cases.len());
        for (file, c) in &cases {
            let what = format!("{file}: {}", c["name"]);
            let frame = frame_of(&c["typed"]);
            let back = serde_json::to_value(&frame).unwrap();
            assert!(alike(&back, &c["typed"]), "{what}: the standard JSON back is {back}");
            if file == "event.json" {
                continue; // one way: core makes them from its EventOut
            }
            assert_eq!(typed(&c["today"]).as_ref(), Some(&frame), "{what}: today's frame read");
            if c["one_way"] == true {
                continue; // a node's before TYPES-9: its blocks are written back as blocks.proto's
            }
            let written = today(&frame).unwrap_or_else(|| panic!("{what}: not written"));
            assert!(alike(&written, &c["today"]), "{what}: today's frame written as {written}");
        }
    }

    fn offer_of(today: &Value) -> crate::proto::Offer {
        let extensions = serde_json::from_value(today["extensions"].clone()).unwrap();
        let clients = today["clients"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| crate::clients::Installed {
                id: c["id"].as_str().unwrap().into(),
                version: c["version"].as_str().unwrap().into(),
                how: c["how"].as_str().unwrap().into(),
            })
            .collect();
        crate::proto::Offer { kinds: serde_json::from_value(today["kinds"].clone()).unwrap(), extensions, clients }
    }

    #[test]
    fn the_nodes_own_frames_are_the_fixtures() {
        let c = case("hello.json", "node");
        let offer = offer_of(&c["today"]);
        let hello = Hello::new("studio", "studio", &offer);
        let mut want = c["today"].clone();
        want["version"] = VERSION.into();
        assert_eq!(serde_json::to_value(&hello).unwrap(), want);
        let mut typed_hello = frame_of(&c["typed"]);
        if let Some(frame::Kind::NodeHello(h)) = typed_hello.kind.as_mut() {
            h.version = VERSION.into();
        }
        assert_eq!(frame(pb::NodeHelloFrame::from(&hello)), typed_hello);
        assert_eq!(typed(&want), Some(typed_hello));

        let c = case("update.json", "update");
        let offer = offer_of(&c["today"]);
        let update = Update::new(&offer);
        assert_eq!(serde_json::to_value(&update).unwrap(), c["today"]);
        assert_eq!(frame(pb::UpdateFrame::from(&update)), frame_of(&c["typed"]));

        // a Today section's target goes as a Struct
        let section = TodaySection {
            id: "accounts".into(),
            title: "Accounts".into(),
            pane: "accounts".into(),
            target: json!({"team": "eng", "n": 2}),
        };
        let ext =
            Extension { id: "rota".into(), version: "0.9.1".into(), state: "running".into(), today: vec![section] };
        let offer = crate::proto::Offer { extensions: vec![ext], ..Default::default() };
        let update = Update::new(&offer);
        assert_eq!(Some(frame(pb::UpdateFrame::from(&update))), typed(&serde_json::to_value(&update).unwrap()));

        for name in ["a tool call", "a query, no body"] {
            let c = case("call.json", name);
            let t = &c["today"];
            let headers =
                allowed_headers(t["headers"].as_object().unwrap().iter().map(|(k, v)| (k, v.as_str().unwrap())));
            let body = (!t["body"].is_null()).then(|| RawValue::from_string(t["body"].to_string()).unwrap());
            let call = Call {
                t: "call",
                id: t["id"].as_u64().unwrap(),
                method: t["method"].as_str().unwrap(),
                path: t["path"].as_str().unwrap(),
                query: t["query"].as_object().unwrap(),
                headers: &headers,
                body: body.as_deref(),
            };
            assert_eq!(serde_json::to_value(&call).unwrap(), *t, "{name}");
            assert_eq!(frame(pb::CallFrame::from(&call)), frame_of(&c["typed"]), "{name}");
        }
    }

    #[test]
    fn what_core_sends_reads_through_incoming() {
        let mut read = 0;
        for (file, c) in cases() {
            let t = &c["today"];
            let node_reads = ["reply", "command", "cancel", "error", "welcome"].contains(&t["t"].as_str().unwrap());
            if c["from"] != "core" || !node_reads || t.get("app").is_some() {
                continue;
            }
            let f: Incoming = serde_json::from_str(&t.to_string()).unwrap();
            assert_eq!(f.typed(), Some(frame_of(&c["typed"])), "{file}: {}", c["name"]);
            read += 1;
            if f.t == "command" {
                // and the job as stream.rs hands it on, created_at kept
                let job = Command {
                    id: f.id.unwrap(),
                    kind: f.kind.clone().unwrap(),
                    params: f.params.clone().unwrap_or_default(),
                    machine: f.machine.clone(),
                    created_at: f.created_at,
                    created_by: f.created_by.clone(),
                };
                assert_eq!(Some(frame(pb::CommandFrame::from(&job))), f.typed(), "{}", c["name"]);
            }
        }
        assert_eq!(read, 9, "core's replies, commands, cancel, error and a node's welcome");
        let f: Incoming = serde_json::from_str(r#"{"t": "command", "id": 412}"#).unwrap();
        assert_eq!(f.typed(), None, "a command needs its kind");
        let f: Incoming = serde_json::from_str(r#"{"t": "gap", "cursor": "evt_1"}"#).unwrap();
        assert_eq!(f.typed(), None, "not a frame the node reads");
    }

    #[test]
    fn the_unknown_is_skipped_and_the_wrong_refused() {
        for v in [
            json!({"t": "hologram", "id": 1}),
            json!({"t": "term_ctl", "id": "term_7", "op": "teleport"}),
            json!({"t": "pane", "id": "pane_12", "seq": 1, "op": "teleport"}),
            json!({"t": "pane_ctl", "id": "pane_12", "op": "teleport"}),
            json!({"t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "hologram"}),
            json!({"t": "term_ctl", "id": "term_7", "op": "driver", "handle": "scene", "until": 1, "mode": "fly"}),
            json!({"t": 7}),
            json!(["t", "hello"]),
        ] {
            assert_eq!(typed(&v), None, "{v}");
        }
        // a field of the wrong type: the frame isn't one
        for v in [
            json!({"t": "config", "version": "14"}),
            json!({"t": "config", "version": 14.0}),
            json!({"t": "term", "id": "term_7", "seq": -1, "data": ""}),
            json!({"t": "term", "id": "term_7", "seq": 0, "data": "not base64!"}),
            json!({"t": "term_ctl", "id": "term_7", "op": "keys", "on": 1}),
            json!({"t": "term_ctl", "id": "term_7", "op": "resize", "cols": 100}),
            json!({"t": "command", "id": 412, "kind": "node_ping", "params": "x"}),
            json!({"t": "welcome", "protocol": 1, "core": "0.1.0", "app": null, "cursor": "evt_1", "ping": 20}),
            json!({"t": "hello", "protocol": 1, "node": "studio", "kinds": "node_ping"}),
        ] {
            assert_eq!(typed(&v), None, "{v}");
        }
        // a field this side doesn't know is skipped, both ways
        let c = case("command.json", "for a machine, by a member");
        let mut later = c["today"].clone();
        later["priority"] = json!("high");
        assert_eq!(typed(&later), typed(&c["today"]));
        let mut later = c["typed"].clone();
        later["command"]["priority"] = json!("PRIORITY_HIGH");
        assert_eq!(frame_of(&later), frame_of(&c["typed"]));
        // and so is a kind: a Frame with none set, which today() doesn't write
        let tomorrow = frame_of(&json!({"hologram": {"id": "h_1"}}));
        assert_eq!(tomorrow.kind, None);
        assert_eq!(today(&tomorrow), None);
        // an event is core's, one way
        let event = pb::Frame { kind: Some(pb::EventFrame::default().into()), ..Default::default() };
        assert_eq!(today(&event), None);
    }

    #[test]
    fn a_custom_blocks_value_reads_once_the_registry_is_in() {
        crate::types::install_registry(); // as main does first
        let v = json!({"t": "pane", "id": "pane_1", "seq": 1, "op": "set", "blocks": [
            {"name": "h", "text": {"markdown": "Cut 3"}},
            {"name": "x", "custom": {"type": "resolve.timeline",
                                     "value": {"@type": "type.googleapis.com/google.protobuf.Struct",
                                               "value": {"clips": 3, "name": "Cut 3"}}}}]});
        let f = typed(&v).expect("a typed set with a Custom block");
        let Some(frame::Kind::Pane(p)) = &f.kind else { panic!("a pane frame") };
        let Some(pane_frame::Op::Set(s)) = &p.op else { panic!("a set") };
        let Some(block::Family::Custom(c)) = &s.blocks[1].family else { panic!("a Custom block") };
        assert!(!c.value.value.is_empty(), "its Struct, packed");
        let back = today(&f).unwrap();
        assert!(alike(&back, &v), "written back as it came: {back}");
    }

    #[test]
    fn whole_numbers_and_times_come_back_as_they_went() {
        let v = json!({"t": "call", "id": 1, "method": "GET", "path": "/v1/x", "query": {"n": 2, "f": 2.5},
                       "headers": {}, "body": [1, 1.5, {"deep": 3}, null, true, "s"]});
        let back = today(&typed(&v).unwrap()).unwrap();
        assert_eq!(back["query"]["n"], json!(2));
        assert_eq!(back["query"]["f"], json!(2.5));
        assert_eq!(back["body"], json!([1, 1.5, {"deep": 3}, null, true, "s"]));
        // a body is JSON text: a JSON-RPC id of 3 stays 3, never 3.0 as a Value's writer would make it
        let Some(frame::Kind::Call(c)) = typed(&v).unwrap().kind else { panic!("a call") };
        assert_eq!(c.body.as_deref(), Some(r#"[1,1.5,{"deep":3},null,true,"s"]"#));
        // and the node's own call's body goes byte for byte, spaces and all
        let raw = RawValue::from_string(r#"{"jsonrpc": "2.0", "id": 3}"#.into()).unwrap();
        let (query, headers) = (Obj::new(), std::collections::BTreeMap::new());
        let call = Call { t: "call", id: 1, method: "POST", path: "/mcp", query: &query, headers: &headers, body: Some(&raw) };
        assert_eq!(pb::CallFrame::from(&call).body.as_deref(), Some(r#"{"jsonrpc": "2.0", "id": 3}"#));
        // a command's created_at, to the nanosecond and back to the same double
        for at in [1791040000.25, 1791040001.5, 1_791_040_000.123_456_7, 1791040000.0] {
            let v = json!({"t": "command", "id": 1, "kind": "k", "params": {}, "created_at": at});
            assert_eq!(today(&typed(&v).unwrap()).unwrap()["created_at"].as_f64(), Some(at), "{at}");
        }
        // welcome's seconds: whole ones as integers, else as they were
        let v =
            json!({"t": "welcome", "protocol": 1, "core": "0.1.0", "node": "studio", "ping": 20, "pane_resume": 2.5});
        let back = today(&typed(&v).unwrap()).unwrap();
        assert_eq!((back["ping"].clone(), back["pane_resume"].clone()), (json!(20), json!(2.5)));
        assert!(back["ping"].is_i64());
    }

    #[test]
    fn blocks_other_than_text_and_heading_stay_whole() {
        let blocks = json!([
            {"type": "heading", "id": "h", "text": "PR 42", "level": 2, "subtitle": "merged"},
            {"type": "heading", "text": "No level"},
            {"type": "text", "markdown": "Plain."},
            {"type": "text", "id": "t", "markdown": "With a tone", "tone": "good"},
            {"type": "list", "id": "l", "items": [{"id": "r1", "title": "One", "count": 3}]},
            {"type": "stat", "label": "Tests", "value": "1584/0", "tone": "good"},
        ]);
        let v = json!({"t": "pane", "id": "pane_12", "seq": 3, "op": "set", "blocks": blocks});
        let f = typed(&v).unwrap();
        let Some(frame::Kind::Pane(p)) = &f.kind else { panic!("a pane frame") };
        let Some(pane_frame::Op::Set(s)) = &p.op else { panic!("a set") };
        let families: Vec<&str> = s
            .blocks
            .iter()
            .map(|b| match b.family.as_ref().unwrap() {
                block::Family::Text(_) => "text",
                block::Family::Custom(_) => "custom",
                _ => "other",
            })
            .collect();
        assert_eq!(families, ["text", "text", "text", "custom", "custom", "custom"]);
        assert_eq!(s.blocks[0].name.as_deref(), Some("h"));
        let back: Vec<Value> = s.blocks.iter().map(|b| block_dict(b).unwrap()).collect();
        assert!(alike(&Value::Array(back), &blocks), "read the way they came");
        let written = today(&f).unwrap();
        assert_eq!(written["blocks"][0], json!({"name": "h", "text": {"markdown": "PR 42", "heading": {"level": 2, "subtitle": "merged"}}}));
        // a block that isn't an object: the frame isn't one
        let v = json!({"t": "pane", "id": "pane_12", "seq": 3, "op": "set", "blocks": ["text"]});
        assert_eq!(typed(&v), None);
    }

    #[test]
    fn a_job_id_that_isnt_a_number_isnt_written() {
        let f = pb::Frame {
            kind: Some(pb::CancelFrame { id: id!(JobId, "job_x".into()).into(), ..Default::default() }.into()),
            ..Default::default()
        };
        assert_eq!(today(&f), None);
    }
}
