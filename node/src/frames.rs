//! The stream's frames (docs/dev/stream.md, protocol 2) as stream.proto's Frame, and today's `{"t": …}` objects for
//! them (TYPES-6, TYPES-12): the node's half of core's typed/stream.py, and proto/fixtures/stream holds both to the same
//! frames.
//!
//! The wire is the Frame in the standard JSON (stream.rs, cli/attach.rs). The node's own frames go as theirs (the
//! `From` impls for proto.rs's `Hello`, `Update` and `Call`, and [`command_of`] for a command coming in). The terminals
//! and the panes still build and read today's objects, which [`typed`] and [`today`] turn into Frames and back at the
//! stream; so does the tests' stand-in core (`pointman frames`). A frame comes back the same as it went in, the same
//! being what its readers take alike: a field left out, null or empty, and a number by its value (2 and 2.0).
//!
//! - **hello and welcome** are a node's or an app's: an app's hello says `kind: "app"`, an app's welcome names its
//!   `app`.
//! - **Lists stay open:** a kind or an op this side doesn't know is None (skipped), and so is a frame with a field of
//!   the wrong type: never an error.
//! - **References** are their Refs (TYPES-20: `term_7` a TerminalRef's id, a machine's name `{"name": "studio"}`, a
//!   handle a MemberRef's name), a command's own id its text (412 is `job_412`), times Timestamps (a
//!   command's `created_at` in unix seconds, a driver's `until`) and Durations (welcome's `ping`, `pane_resume`,
//!   `term_resume`, in seconds today), a terminal's and a page's bytes base64 both ways, a file's `last` is `!more`.
//! - **A command's params** are its kind's message (jobs.proto's JobParams, through jobparams.rs), an extension's
//!   command's whole: they come back as that message carries them, a null or empty field left out.
//! - **What stays free-form** (a call's query and body, a reply's body, a board, a pane input's fields, a target) comes
//!   back with its whole numbers as integers: a Struct keeps each as a double.
//! - **A pane's content** is panes.proto's PaneContent and its changes PaneEdits (`edit`, TYPES-9): a `set`'s blocks are
//!   blocks.proto's, as extensions hand them to the node.
//! - **An event** is core's to make (from its EventOut), one way: [`today`] writes none.

use base64::alphabet;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use serde_json::{json, Map, Value};

use buffa_types::google::protobuf::{value::Kind as PbKind, Duration, ListValue, Struct, Timestamp};

use crate::proto::{Call, Command, Extension, Hello, Update};
use crate::types::pointman::v1::{
    self as pb, call_relay_frame, frame, node_offer, pane_ctl_frame, pane_frame, term_ctl_frame,
};

type Obj = Map<String, Value>;
type PbValue = buffa_types::google::protobuf::Value;

/// Base64 as Python's b64decode(validate=True) reads it: padded, nothing outside the alphabet.
const B64: GeneralPurpose =
    GeneralPurpose::new(&alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true));
/// A Timestamp's range: years 1 to 9999.
const SECONDS: std::ops::RangeInclusive<i64> = -62_135_596_800..=253_402_300_799;

/// A reference by its id: `id!(PaneRef, "pane_12")`.
macro_rules! id {
    ($ty:ident, $value:expr) => {
        pb::$ty { id: $value, ..Default::default() }
    };
}

/// A reference by its name: a machine's (`studio`), a member's handle.
macro_rules! named {
    ($ty:ident, $value:expr) => {
        pb::$ty { name: $value, ..Default::default() }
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

/// A handle as a MemberRef's name: the wire has no @.
fn handle_of(h: &str) -> pb::MemberRef {
    named!(MemberRef, h.trim_start_matches('@').into())
}

/// A MemberRef's handle: its name, "" when it has none.
fn handle_out(m: &pb::MemberRef) -> Value {
    Value::from(m.name.as_str())
}

/// A machine's name, from its MachineRef.
fn machine_out(m: &pb::MachineRef) -> &str {
    m.name.as_str()
}

/// A job's number, from its id (`job_412`).
fn job_number(id: &str) -> Option<i64> {
    id.strip_prefix("job_").unwrap_or(id).parse().ok()
}

fn job(v: &Value) -> Option<String> {
    Some(format!("job_{}", int::<i128>(v)?))
}

/// Text shaped like an id (`task_412`), which a name never is (refs.toml's rule).
fn id_shaped(s: &str) -> bool {
    s.split_once('_').is_some_and(|(k, n)| {
        !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase()) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// An item as today writes it, its id or its name (`task_412`, `MB-12`), as its ItemRef.
fn item(t: &str) -> pb::ItemRef {
    if id_shaped(t) {
        id!(ItemRef, t.into())
    } else {
        named!(ItemRef, t.into())
    }
}

/// An ItemRef as today writes it: its name, else its id.
fn item_out(i: &pb::ItemRef) -> &str {
    if i.name.is_empty() {
        &i.id
    } else {
        &i.name
    }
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

/// A Frame off the wire: what this side doesn't know (a field, an op, a kind, an enum's word) skipped, never refused
/// for it.
pub fn read(text: &str) -> serde_json::Result<pb::Frame> {
    let open = buffa::json::JsonParseOptions::new().ignore_unknown_enum_values(true);
    buffa::json::with_json_parse_options(&open, || serde_json::from_str(text))
}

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
        "cancel" => pb::CancelFrame { job: id!(JobRef, job(d.get("id")?)?).into(), ..Default::default() }.into(),
        "update" => pb::UpdateFrame { offer: offer(d)?.into(), ..Default::default() }.into(),
        "error" => pb::ErrorFrame { message: text(d.get("error")?)?, ..Default::default() }.into(),
        "config" => config(v)?.into(),
        "themes" => themes(v)?.into(),
        "vault" => vault(v)?.into(),
        "notes" => pb::NotesFrame::default().into(),
        "syncs" => pb::SyncsFrame::default().into(),
        "job_ended" => job_ended(d)?.into(),
        "gap" => pb::GapFrame { cursor: id!(EventRef, text(d.get("cursor")?)?).into(), ..Default::default() }.into(),
        "term" => term(v)?.into(),
        "term_ctl" => term_ctl(v)?.into(),
        "pane" => pane(v)?.into(),
        "pane_ctl" => pane_ctl(v)?.into(),
        "panes_held" => pb::PanesHeldFrame {
            ids: texts(d, "ids")?.into_iter().map(|i| id!(PaneRef, i)).collect(),
            ..Default::default()
        }
        .into(),
        // the traces an app shows (MB-669): core follows their runs' events to it
        "traces_held" => pb::TracesHeldFrame {
            runs: texts(d, "runs")?.into_iter().map(|i| id!(RunRef, i)).collect(),
            channels: texts(d, "channels")?.into_iter().map(|i| id!(ChannelRef, i)).collect(),
            ..Default::default()
        }
        .into(),
        "call_relay" => call_relay(v)?.into(),
        "draft" => draft(d)?.into(),
        "drafts_held" => pb::DraftsHeldFrame {
            channels: texts(d, "channels")?.into_iter().map(|i| id!(ChannelRef, i)).collect(),
            threads: texts(d, "threads")?.into_iter().map(|i| id!(PostRef, i)).collect(),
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
        let mut x = node_offer::Extension { id: text(e.get("id")?)?, ..Default::default() };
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
    for c in list(d, "harnesses")? {
        let c = c.as_object()?;
        out.harnesses.push(node_offer::Harness {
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
            h.after = id!(EventRef, text(v)?).into();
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
        h.machine = named!(MachineRef, text(v)?).into();
    }
    // the calls it hosts (VOICE-16)
    if let Some(v) = given(d, "calls") {
        h.calls = v.as_array()?.iter().map(|c| Some(id!(CallRef, text(c)?))).collect::<Option<_>>()?;
    }
    // the run steps it holds (FLOW-37)
    if let Some(v) = given(d, "run_steps") {
        h.run_steps = v.as_array()?.iter().map(|j| Some(id!(JobRef, text(j)?))).collect::<Option<_>>()?;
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
                cursor: id!(EventRef, text(d.get("cursor")?)?).into(),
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
    // this node's machine, both halves (TYPES-20): an object on today's frame too
    if let Some(v) = given(d, "machine") {
        w.machine = serde_json::from_value::<pb::MachineRef>(v.clone()).ok()?.into();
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
    let mut c = pb::CommandFrame { id: job(d.get("id")?)?, kind, params: params.into(), ..Default::default() };
    if let Some(v) = given(d, "machine") {
        c.machine = named!(MachineRef, text(v)?).into();
    }
    if let Some(v) = given(d, "created_at") {
        c.created_at = time(v)?.into();
    }
    if let Some(v) = given(d, "created_by") {
        c.created_by = handle(v)?.into();
    }
    Some(c)
}

/// A draft frame (MB-1206), as typed/stream.py's `_draft` reads it.
fn draft(d: &Obj) -> Option<pb::DraftFrame> {
    use pb::draft_frame::{part::Part as P, End, Op, Part, Words};
    let mut f = pb::DraftFrame {
        run: id!(RunRef, text(d.get("run")?)?).into(),
        call: text(d.get("call")?)?,
        ..Default::default()
    };
    if let Some(v) = d.get("channel") {
        f.channel = id!(ChannelRef, text(v)?).into();
    }
    if let Some(v) = d.get("in_thread") {
        f.in_thread = id!(PostRef, text(v)?).into();
    }
    if let Some(v) = d.get("author") {
        f.author =
            pb::MemberRef { id: text(v.get("id")?)?, name: text(v.get("handle")?)?, ..Default::default() }.into();
    }
    f.op = Some(match d.get("op")?.as_str()? {
        "words" => {
            let part = |v: &Value| {
                let (k, v) = v.as_object()?.iter().next()?;
                let part = match k.as_str() {
                    "text" => P::Text(text(v)?),
                    "other" => P::Other(text(v)?),
                    _ => return None,
                };
                Some(Part { part: Some(part), ..Default::default() })
            };
            Op::from(Words { parts: list(d, "parts")?.iter().map(part).collect::<Option<_>>()?, ..Default::default() })
        }
        "end" => {
            let mut e = End::default();
            if let Some(p) = d.get("post") {
                e.post = id!(PostRef, text(p)?).into();
            }
            Op::from(e)
        }
        _ => return None,
    });
    Some(f)
}

fn draft_out(f: &pb::DraftFrame) -> Option<Value> {
    use pb::draft_frame::{part::Part as P, Op};
    let mut out = json!({"t": "draft", "run": f.run.id, "call": f.call});
    if let Some(c) = f.channel.as_option() {
        out["channel"] = c.id.as_str().into();
    }
    if let Some(p) = f.in_thread.as_option() {
        out["in_thread"] = p.id.as_str().into();
    }
    if let Some(a) = f.author.as_option() {
        out["author"] = json!({"id": a.id, "handle": a.name});
    }
    match f.op.as_ref()? {
        Op::Words(w) => {
            out["op"] = "words".into();
            out["parts"] = w
                .parts
                .iter()
                .map(|p| match &p.part {
                    Some(P::Text(t)) => json!({"text": t}),
                    Some(P::Other(k)) => json!({"other": k}),
                    None => json!({"other": ""}),
                })
                .collect();
        }
        Op::End(e) => {
            out["op"] = "end".into();
            if let Some(p) = e.post.as_option() {
                out["post"] = p.id.as_str().into();
            }
        }
    }
    Some(out)
}

/// A job_ended frame (EXT-238): a job on another machine is over, as stream.py's `push_ended` writes it.
fn job_ended(d: &Obj) -> Option<pb::JobEndedFrame> {
    use pb::job::State;
    let state = match d.get("status")?.as_str()? {
        "done" => State::STATE_DONE,
        "failed" => State::STATE_FAILED,
        "cancelled" => State::STATE_CANCELLED,
        _ => return None,
    };
    let kind = text(d.get("kind")?)?;
    let mut e = pb::JobEndedFrame { job: id!(JobRef, job(d.get("id")?)?).into(), state: state.into(), ..Default::default() };
    if let Some(v) = given(d, "message") {
        e.message = Some(text(v)?);
    }
    if let Some(v) = given(d, "result") {
        if let Some(r) = crate::jobparams::result_pb(&kind, v.as_object().map(|_| v)?).ok()? {
            e.result = r.into();
        }
    }
    e.kind = kind;
    Some(e)
}

/// How a job_ended frame's job ended: its number, `done`, `failed` or `cancelled`, what it last said and what it gave
/// (as today's JSON, as the node that ran it reports it). None for a job that isn't over, or an id that isn't a job's.
pub fn ended_of(e: &pb::JobEndedFrame) -> Option<(i64, &'static str, String, Option<Value>)> {
    use pb::job::State;
    let status = match e.state.as_known()? {
        State::STATE_DONE => "done",
        State::STATE_FAILED => "failed",
        State::STATE_CANCELLED => "cancelled",
        _ => return None,
    };
    let result = e.result.as_option().map(crate::jobparams::result_value).filter(|r| !r.is_null());
    Some((job_number(&e.job.id)?, status, e.message.clone().unwrap_or_default(), result))
}

/// A config frame (stream.rs matches it as JSON): the settings' new version.
pub fn config(v: &Value) -> Option<pb::ConfigFrame> {
    Some(pb::ConfigFrame { version: int(v.get("version")?)?, ..Default::default() })
}

/// A themes frame (stream.rs matches it as JSON).
pub fn themes(v: &Value) -> Option<pb::ThemesFrame> {
    Some(pb::ThemesFrame { version: int(v.get("version")?)?, ..Default::default() })
}

/// A vault frame (MB-730): the workspace's vault changed, so what the node keeps of it is checked again.
pub fn vault(v: &Value) -> Option<pb::VaultFrame> {
    Some(pb::VaultFrame { version: int(v.get("version")?)?, ..Default::default() })
}

/// A terminal's bytes (terminals.rs reads and writes them as JSON).
pub fn term(v: &Value) -> Option<pb::TermFrame> {
    let d = v.as_object()?;
    Some(pb::TermFrame {
        terminal: id!(TerminalRef, text(d.get("id")?)?).into(),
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
        out.terminal = id!(TerminalRef, text(v)?).into();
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
                    terminal: id!(TerminalRef, text(c.get("id")?)?).into(),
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
        pb::PaneFrame { pane: id!(PaneRef, text(d.get("id")?)?).into(), seq: int(d.get("seq")?)?, ..Default::default() };
    let op: p::Op = match d.get("op").and_then(Value::as_str)? {
        "set" => {
            let mut s = pb::PaneContent::default();
            match d.get("board") {
                Some(board) => s.board = object(board)?.into(),
                None => {
                    let blocks = d.get("blocks")?.as_array()?;
                    s.blocks = blocks
                        .iter()
                        .map(|b| b.as_object().and_then(|_| serde_json::from_value(b.clone()).ok()))
                        .collect::<Option<_>>()?;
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
        "message" => p::Message { data: pb_value(d.get("data")?).into(), ..Default::default() }.into(),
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
        out.pane = id!(PaneRef, text(v)?).into();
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
            // a video pane people may control (EXT-156)
            if let Some(v) = given(d, "control") {
                o.control = Some(boolean(v)?);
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
            if let Some(v) = given(c, "channel") {
                ctx.channel = id!(ChannelRef, text(v)?).into();
            }
            if let Some(v) = given(c, "post") {
                ctx.post = id!(PostRef, text(v)?).into();
            }
            if let Some(v) = given(c, "file") {
                ctx.file = id!(FileRef, text(v)?).into();
            }
            if let Some(v) = given(c, "item") {
                ctx.item = item(&text(v)?).into();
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
                    device: named!(DeviceRef, text(by.get("device")?)?).into(),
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
                // a hosted call's pane is claimed by its call, with no extension or open (VOICE-16)
                let call = c.get("call").and_then(Value::as_str).map(str::to_string);
                let (extension, open) = match &call {
                    Some(_) => (None, String::new()),
                    None => (Some(id!(ExtensionRef, text(c.get("extension")?)?)), text(c.get("open")?)?),
                };
                Some(pc::resume::Claim {
                    pane: id!(PaneRef, text(c.get("id")?)?).into(),
                    extension: extension.into(),
                    open,
                    call: call.map(|v| id!(CallRef, v)).into(),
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

/// An agent's live session in a call hosted on another machine (VOICE-23, docs/dev/calls.md "Agents from other
/// machines"): today's `{t: call_relay, call, agent, op, …its fields flat}`, as core's typed/stream.py reads it.
/// What's shown with a say or a looked (VOICE-30): [{caption, jpeg}], each JPEG as base64.
fn shown(d: &Obj) -> Option<Vec<call_relay_frame::Shown>> {
    let Some(v) = given(d, "shown") else { return Some(Vec::new()) };
    v.as_array()?
        .iter()
        .map(|s| {
            let s = s.as_object()?;
            let mut out = call_relay_frame::Shown { caption: text(s.get("caption")?)?, ..Default::default() };
            if let Some(v) = given(s, "jpeg") {
                out.jpeg = Some(bytes(v)?);
            }
            Some(out)
        })
        .collect()
}

fn shown_out(shown: &[call_relay_frame::Shown]) -> Value {
    shown
        .iter()
        .map(|s| {
            let mut o = Obj::new();
            o.insert("caption".into(), s.caption.clone().into());
            insert_some(&mut o, "jpeg", s.jpeg.as_ref().map(|j| B64.encode(j)));
            Value::Object(o)
        })
        .collect()
}

pub fn call_relay(v: &Value) -> Option<pb::CallRelayFrame> {
    use call_relay_frame as cr;
    let d = v.as_object()?;
    let mut out = pb::CallRelayFrame {
        call: id!(CallRef, text(d.get("call")?)?).into(),
        agent: handle_of(&text(d.get("agent")?)?).into(),
        ..Default::default()
    };
    // VOICE-28: the sender's count of its frames in the session; none, or 0, for core's own
    if let Some(v) = d.get("n").filter(|v| !falsy(v)) {
        out.n = int(v)?;
    }
    let seq = || int::<i64>(d.get("seq")?);
    let op: cr::Op = match d.get("op").and_then(Value::as_str)? {
        "join" => {
            let mut j = cr::Join::default();
            if let Some(v) = given(d, "instructions") {
                j.instructions = Some(text(v)?);
            }
            if let Some(v) = given(d, "effort") {
                j.effort = Some(text(v)?);
            }
            if let Some(v) = given(d, "direct") {
                j.direct = direct(v)?.into();
            }
            if let Some(v) = given(d, "secret") {
                j.secret = Some(bytes(v)?);
            }
            j.into()
        }
        "hello" => cr::Hello { secret: bytes(d.get("secret")?)?, ..Default::default() }.into(),
        "ack" => cr::Ack { n: int(d.get("acked")?)?, ..Default::default() }.into(),
        "joined" => {
            let mut j = cr::Joined { live: id!(RunRef, text(d.get("live")?)?).into(), ..Default::default() };
            if let Some(v) = given(d, "voice") {
                j.voice = Some(text(v)?);
            }
            if let Some(v) = given(d, "voice_speed") {
                j.voice_speed = Some(v.as_f64()?);
            }
            j.into()
        }
        "say" => cr::Say { text: text(d.get("text")?)?, shown: shown(d)?, ..Default::default() }.into(),
        // VOICE-30: on a direct stream only
        "look" => {
            let mut l = cr::Look { id: int(d.get("id")?)?, ..Default::default() };
            if let Some(v) = given(d, "share") {
                l.share = id!(CallShareRef, text(v)?).into();
            }
            if let Some(v) = given(d, "region") {
                let r = v.as_object()?;
                let f = |k: &str| r.get(k).and_then(Value::as_f64);
                l.region = cr::Region { x: f("x")?, y: f("y")?, w: f("w")?, h: f("h")?, ..Default::default() }.into();
            }
            l.into()
        }
        "looked" => {
            let mut l = cr::Looked { id: int(d.get("id")?)?, shown: shown(d)?, ..Default::default() };
            if let Some(v) = given(d, "error") {
                l.error = Some(text(v)?);
            }
            l.into()
        }
        "interrupt" => cr::Interrupt::default().into(),
        "leave" => cr::Leave::default().into(),
        "text" => cr::Text { seq: seq()?, text: text_or(d, "text", "")?, ..Default::default() }.into(),
        "tool" => cr::Tool {
            seq: seq()?,
            name: text(d.get("name")?)?,
            state: text(d.get("state")?)?,
            id: text_or(d, "id", "")?,
            text: text_or(d, "text", "")?,
            ..Default::default()
        }
        .into(),
        "turn" => cr::Turn {
            seq: seq()?,
            text: text_or(d, "text", "")?,
            interrupted: match d.get("interrupted") {
                None => false,
                Some(v) => boolean(v)?,
            },
            ..Default::default()
        }
        .into(),
        "left" => {
            let mut l = cr::Left { seq: seq()?, reason: text(d.get("reason")?)?, ..Default::default() };
            if let Some(v) = given(d, "error") {
                l.error = Some(text(v)?);
            }
            l.into()
        }
        _ => return None,
    };
    out.op = Some(op);
    Some(out)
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
            insert_some(o, "machine", h.machine.as_option().map(machine_out));
            offer_out(&h.offer, o);
            if !h.calls.is_empty() {
                o.insert("calls".into(), h.calls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().into());
            }
            if !h.run_steps.is_empty() {
                o.insert("run_steps".into(), h.run_steps.iter().map(|j| j.id.as_str()).collect::<Vec<_>>().into());
            }
            out
        }
        K::AppHello(h) => {
            let mut out = json!({"t": "hello", "protocol": h.protocol, "kind": "app", "app": h.app,
                                 "version": h.version});
            insert_some(out.as_object_mut()?, "after", h.after.as_option().map(|a| a.id.as_str()));
            out
        }
        K::NodeWelcome(w) => {
            let mut out = json!({"t": "welcome", "protocol": w.protocol, "core": w.core, "node": w.node,
                                 "ping": duration_out(&w.ping)});
            let o = out.as_object_mut()?;
            insert_some(o, "pane_resume", w.pane_resume.as_option().map(duration_out));
            insert_some(o, "term_resume", w.term_resume.as_option().map(duration_out));
            insert_some(o, "machine", w.machine.as_option().map(|m| json!({"id": m.id, "name": m.name})));
            out
        }
        K::AppWelcome(w) => json!({"t": "welcome", "protocol": w.protocol, "core": w.core, "app": w.app,
                                   "cursor": w.cursor.id, "ping": duration_out(&w.ping),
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
                                "machine": c.machine.as_option().map(machine_out),
                                "created_at": c.created_at.as_option().map(time_out),
                                "created_by": c.created_by.as_option().map(handle_out)}),
        K::Cancel(c) => json!({"t": "cancel", "id": job_number(&c.job.id)?}),
        K::Update(u) => {
            let mut out = json!({"t": "update"});
            offer_out(&u.offer, out.as_object_mut()?);
            out
        }
        K::Error(e) => json!({"t": "error", "error": e.message}),
        K::Config(c) => json!({"t": "config", "version": c.version}),
        K::Themes(c) => json!({"t": "themes", "version": c.version}),
        K::Vault(c) => json!({"t": "vault", "version": c.version}),
        K::Notes(_) => json!({"t": "notes"}),
        K::Syncs(_) => json!({"t": "syncs"}),
        K::JobEnded(e) => {
            let (id, status, _, result) = ended_of(e)?;
            json!({"t": "job_ended", "id": id, "kind": e.kind, "status": status, "message": e.message, "result": result})
        }
        K::Gap(g) => json!({"t": "gap", "cursor": g.cursor.id}),
        K::Term(t) => json!({"t": "term", "id": t.terminal.id, "seq": t.seq, "data": B64.encode(&t.data)}),
        K::TermCtl(x) => term_ctl_out(x)?,
        K::Pane(x) => pane_out(x)?,
        K::PaneCtl(x) => pane_ctl_out(x)?,
        K::PanesHeld(p) => {
            json!({"t": "panes_held", "ids": p.ids.iter().map(|i| i.id.as_str()).collect::<Vec<_>>()})
        }
        K::TracesHeld(h) => {
            let runs: Vec<&str> = h.runs.iter().map(|i| i.id.as_str()).collect();
            let channels: Vec<&str> = h.channels.iter().map(|i| i.id.as_str()).collect();
            json!({"t": "traces_held", "runs": runs, "channels": channels})
        }
        K::CallRelay(r) => call_relay_out(r)?,
        K::Draft(f) => draft_out(f)?,
        K::DraftsHeld(h) => {
            let channels: Vec<&str> = h.channels.iter().map(|i| i.id.as_str()).collect();
            let threads: Vec<&str> = h.threads.iter().map(|i| i.id.as_str()).collect();
            json!({"t": "drafts_held", "channels": channels, "threads": threads})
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
            let mut x = json!({"id": e.id, "version": e.version, "state": e.state});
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
    let harnesses: Vec<Value> =
        o.harnesses.iter().map(|c| json!({"id": c.id, "version": c.version, "how": c.how})).collect();
    out.insert("kinds".into(), o.kinds.clone().into());
    out.insert("extensions".into(), extensions.into());
    out.insert("harnesses".into(), harnesses.into());
}

fn term_ctl_out(f: &pb::TermCtlFrame) -> Option<Value> {
    use term_ctl_frame::Op;
    let op = f.op.as_ref()?;
    let mut out = Obj::new();
    out.insert("t".into(), "term_ctl".into());
    insert_some(&mut out, "id", f.terminal.as_option().map(|i| i.id.as_str()));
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
                x.terminals.iter().map(|c| json!({"id": c.terminal.id, "epoch": c.epoch})).collect();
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
    out.insert("id".into(), f.pane.id.as_str().into());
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
        Op::Message(x) => ("message", json!({"data": x.data.as_option().map_or(Value::Null, plain)})),
    };
    out.insert("op".into(), word.into());
    out.extend(fields.as_object()?.clone());
    Some(Value::Object(out))
}

fn audio_out(a: &pane_ctl_frame::opened::Audio) -> Value {
    json!({"codec": a.codec, "rate": a.rate, "channels": a.channels})
}

/// A call_relay frame as today's object, as core's typed/stream.py writes it.
pub fn call_relay_out(r: &pb::CallRelayFrame) -> Option<Value> {
    use call_relay_frame::Op;
    let op = r.op.as_ref()?;
    let mut out = Obj::new();
    out.insert("t".into(), "call_relay".into());
    out.insert("call".into(), r.call.id.clone().into());
    out.insert("agent".into(), handle_out(&r.agent));
    if r.n != 0 {
        out.insert("n".into(), r.n.into());
    }
    let word = match op {
        Op::Join(j) => {
            insert_some(&mut out, "instructions", j.instructions.clone());
            insert_some(&mut out, "effort", j.effort.clone());
            if let Some(d) = j.direct.as_option() {
                out.insert("direct".into(), direct_out(d));
            }
            insert_some(&mut out, "secret", j.secret.as_ref().map(|s| B64.encode(s)));
            "join"
        }
        Op::Hello(h) => {
            out.insert("secret".into(), B64.encode(&h.secret).into());
            "hello"
        }
        Op::Ack(a) => {
            out.insert("acked".into(), a.n.into());
            "ack"
        }
        Op::Joined(j) => {
            out.insert("live".into(), j.live.id.clone().into());
            insert_some(&mut out, "voice", j.voice.clone());
            insert_some(&mut out, "voice_speed", j.voice_speed);
            "joined"
        }
        Op::Say(x) => {
            out.insert("text".into(), x.text.clone().into());
            if !x.shown.is_empty() {
                out.insert("shown".into(), shown_out(&x.shown));
            }
            "say"
        }
        Op::Look(x) => {
            out.insert("id".into(), x.id.into());
            insert_some(&mut out, "share", x.share.as_option().map(|s| s.id.as_str()));
            if let Some(r) = x.region.as_option() {
                out.insert("region".into(), serde_json::json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h}));
            }
            "look"
        }
        Op::Looked(x) => {
            out.insert("id".into(), x.id.into());
            if !x.shown.is_empty() {
                out.insert("shown".into(), shown_out(&x.shown));
            }
            insert_some(&mut out, "error", x.error.clone());
            "looked"
        }
        Op::Interrupt(_) => "interrupt",
        Op::Leave(_) => "leave",
        Op::Text(x) => {
            out.insert("seq".into(), x.seq.into());
            out.insert("text".into(), x.text.clone().into());
            "text"
        }
        Op::Tool(x) => {
            out.insert("seq".into(), x.seq.into());
            out.insert("name".into(), x.name.clone().into());
            out.insert("state".into(), x.state.clone().into());
            for (k, v) in [("id", &x.id), ("text", &x.text)].into_iter().filter(|(_, v)| !v.is_empty()) {
                out.insert(k.into(), v.clone().into());
            }
            "tool"
        }
        Op::Turn(x) => {
            out.insert("seq".into(), x.seq.into());
            out.insert("text".into(), x.text.clone().into());
            out.insert("interrupted".into(), x.interrupted.into());
            "turn"
        }
        Op::Left(x) => {
            out.insert("seq".into(), x.seq.into());
            out.insert("reason".into(), x.reason.clone().into());
            insert_some(&mut out, "error", x.error.clone());
            "left"
        }
    };
    out.insert("op".into(), word.into());
    Some(Value::Object(out))
}

fn pane_ctl_out(f: &pb::PaneCtlFrame) -> Option<Value> {
    use pane_ctl_frame::Op;
    let op = f.op.as_ref()?;
    let mut out = Obj::new();
    out.insert("t".into(), "pane_ctl".into());
    insert_some(&mut out, "id", f.pane.as_option().map(|i| i.id.as_str()));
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
                let mut video = json!({"codec": v.codec, "width": v.width, "height": v.height, "fps": v.fps});
                if let Some(a) = v.audio.as_option() {
                    video["audio"] = audio_out(a);
                }
                o.insert("video".into(), video);
            }
            if let Some(c) = x.call.as_option() {
                o.insert("call".into(), json!({"down": audio_out(&c.down), "up": audio_out(&c.up)}));
            }
            insert_some(&mut o, "direct", x.direct.as_option().map(direct_out));
            insert_some(&mut o, "control", x.control);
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
            insert_some(&mut ctx, "channel", c.channel.as_option().map(|i| i.id.as_str()));
            insert_some(&mut ctx, "item", c.item.as_option().map(item_out));
            insert_some(&mut ctx, "agent", c.agent.as_option().map(handle_out));
            insert_some(&mut ctx, "post", c.post.as_option().map(|i| i.id.as_str()));
            insert_some(&mut ctx, "file", c.file.as_option().map(|i| i.id.as_str()));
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
            let by = x.by.as_option().map(|b| json!({"person": handle_out(&b.person), "device": b.device.name}));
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
                    let mut claim = match c.call.as_option() {
                        // a hosted call's pane, by its call (VOICE-16)
                        Some(call) => json!({"id": c.pane.id, "call": call.id,
                                             "target": plain_struct(&c.target), "person": handle_out(&c.person)}),
                        None => json!({"id": c.pane.id, "extension": c.extension.id, "open": c.open,
                                       "target": plain_struct(&c.target), "person": handle_out(&c.person)}),
                    };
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

/// `pointman frames typed|today` (hidden: the tests' stand-in core keeps one of each running): each line of stdin, one
/// of today's frames (`typed`) or a Frame (`today`), written to stdout the other way, a line each; `null` for one that
/// isn't one.
pub fn convert(to_typed: bool) -> anyhow::Result<()> {
    use std::io::{BufRead, Write};
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let got = if to_typed {
            serde_json::from_str(&line).ok().and_then(|v| typed(&v)).map(|f| serde_json::to_string(&f))
        } else {
            read(&line).ok().and_then(|f| today(&f)).map(|v| serde_json::to_string(&v))
        };
        out.write_all(got.transpose()?.as_deref().unwrap_or("null").as_bytes())?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    Ok(())
}

// ---------------------------------------------------------------- the node's own frames, typed

fn offer_pb(
    kinds: &[String],
    extensions: &[Extension],
    harnesses: &[crate::harnesses::Installed],
    report: Option<&crate::proto::SettingsReport>,
) -> pb::NodeOffer {
    pb::NodeOffer {
        // its node.toml and keeping its machine awake (nodesettings.rs, MB-782)
        settings: report.and_then(|r| r.settings.clone()).into(),
        settings_version: report.map(|r| r.version.clone()),
        awake: report.and_then(|r| r.awake.clone()).into(),
        kinds: kinds.to_vec(),
        extensions: extensions
            .iter()
            .map(|e| node_offer::Extension {
                id: e.id.clone(),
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
        harnesses: harnesses
            .iter()
            .map(|c| node_offer::Harness {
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
            machine: named!(MachineRef, h.machine.into()).into(),
            version: h.version.into(),
            offer: offer_pb(h.kinds, h.extensions, h.harnesses, h.report).into(),
            calls: h.calls.iter().take(64).map(|c| id!(CallRef, c.clone())).collect(),
            run_steps: h.run_steps.iter().take(1024).map(|j| id!(JobRef, format!("job_{j}"))).collect(),
            ..Default::default()
        }
    }
}

impl From<&Update<'_>> for pb::UpdateFrame {
    fn from(u: &Update<'_>) -> Self {
        pb::UpdateFrame { offer: offer_pb(u.kinds, u.extensions, u.harnesses, u.report).into(), ..Default::default() }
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

/// A command as the node's jobs take it (proto.rs's Command): its params its kind's member in the standard JSON
/// (jobparams::params_of), its id core's number, who asked by handle. None when its id isn't a job's.
pub fn command_of(c: &pb::CommandFrame) -> Option<Command> {
    Some(Command {
        id: job_number(&c.id)?,
        kind: c.kind.clone(),
        params: crate::jobparams::params_of(&c.params),
        machine: c.machine.as_option().map(|m| m.name.clone()).filter(|n| !n.is_empty()),
        created_at: c.created_at.as_option().map(|t| t.seconds as f64 + f64::from(t.nanos) / 1e9),
        created_by: c.created_by.as_option().map(|m| m.name.clone()).filter(|n| !n.is_empty()),
    })
}

/// A cancel's job, as core's number.
pub fn cancel_of(c: &pb::CancelFrame) -> Option<i64> {
    job_number(&c.job.id)
}

/// A Duration in seconds (welcome's ping and resumes).
pub fn secs(d: &Duration) -> f64 {
    d.seconds as f64 + f64::from(d.nanos) / 1e9
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{allowed_headers, TodaySection, VERSION};
    use crate::types::pointman::v1::block;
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
        assert!(cases.len() >= 65, "{} cases in proto/fixtures/stream", cases.len());
        for (file, c) in &cases {
            let what = format!("{file}: {}", c["name"]);
            let frame = frame_of(&c["typed"]);
            let back = serde_json::to_value(&frame).unwrap();
            assert!(alike(&back, &c["typed"]), "{what}: the standard JSON back is {back}");
            if file == "event.json" {
                continue; // one way: core makes them from its EventOut
            }
            assert_eq!(typed(&c["today"]).as_ref(), Some(&frame), "{what}: today's frame read");
            let written = today(&frame).unwrap_or_else(|| panic!("{what}: not written"));
            assert!(alike(&written, &c["today"]), "{what}: today's frame written as {written}");
        }
    }

    fn offer_of(today: &Value) -> crate::proto::Offer {
        let extensions = serde_json::from_value(today["extensions"].clone()).unwrap();
        let harnesses = today["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| crate::harnesses::Installed {
                id: c["id"].as_str().unwrap().into(),
                version: c["version"].as_str().unwrap().into(),
                how: c["how"].as_str().unwrap().into(),
            })
            .collect();
        crate::proto::Offer {
            kinds: serde_json::from_value(today["kinds"].clone()).unwrap(),
            extensions,
            harnesses,
            report: None,
        }
    }

    #[test]
    fn the_nodes_own_frames_are_the_fixtures() {
        let c = case("hello.json", "node");
        let offer = offer_of(&c["today"]);
        let hello = Hello::new("studio", "studio", &offer);
        let mut want = c["typed"].clone();
        want["nodeHello"]["version"] = VERSION.into();
        assert_eq!(serde_json::to_value(frame(pb::NodeHelloFrame::from(&hello))).unwrap(), want);

        // the calls it hosts (VOICE-16), both ways
        let mut hosting = Hello::new("studio", "studio", &offer);
        hosting.calls = vec!["call_7".into(), "call_9".into()];
        let f = frame(pb::NodeHelloFrame::from(&hosting));
        let calls: Vec<&str> = match f.kind.as_ref() {
            Some(frame::Kind::NodeHello(h)) => h.calls.iter().map(|c| c.id.as_str()).collect(),
            _ => vec![],
        };
        assert_eq!(calls, ["call_7", "call_9"]);
        let back = today(&f).unwrap();
        assert_eq!(back["calls"], json!(["call_7", "call_9"]));
        assert_eq!(serde_json::to_value(typed(&back).unwrap()).unwrap(), serde_json::to_value(&f).unwrap());

        // the run steps it holds (FLOW-37), as the fixture has them
        let c = case("hello.json", "node holding run steps");
        let offer = offer_of(&c["today"]);
        let mut holding = Hello::new("studio", "studio", &offer);
        holding.run_steps = vec![812, 815];
        let mut want = c["typed"].clone();
        want["nodeHello"]["version"] = VERSION.into();
        assert_eq!(serde_json::to_value(frame(pb::NodeHelloFrame::from(&holding))).unwrap(), want);

        let c = case("update.json", "update");
        let offer = offer_of(&c["today"]);
        let update = Update::new(&offer);
        assert_eq!(serde_json::to_value(frame(pb::UpdateFrame::from(&update))).unwrap(), c["typed"]);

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
        let f = frame(pb::UpdateFrame::from(&Update::new(&offer)));
        assert_eq!(today(&f).unwrap()["extensions"][0]["today"][0]["target"], json!({"team": "eng", "n": 2}));

        for name in ["a tool call", "a query, no body"] {
            let c = case("call.json", name);
            let t = &c["today"];
            let headers =
                allowed_headers(t["headers"].as_object().unwrap().iter().map(|(k, v)| (k, v.as_str().unwrap())));
            let body = (!t["body"].is_null()).then(|| RawValue::from_string(t["body"].to_string()).unwrap());
            let call = Call {
                id: t["id"].as_u64().unwrap(),
                method: t["method"].as_str().unwrap(),
                path: t["path"].as_str().unwrap(),
                query: t["query"].as_object().unwrap(),
                headers: &headers,
                body: body.as_deref(),
            };
            assert_eq!(frame(pb::CallFrame::from(&call)), frame_of(&c["typed"]), "{name}");
        }
    }

    /// Core's commands and cancels, as the stream hands them to the node's jobs: the command's params its kind's member,
    /// the same as the test's stand-in core's today's params make (jobparams::params_pb).
    #[test]
    fn what_core_sends_reads_as_the_nodes_jobs() {
        let mut read = 0;
        for (file, c) in cases() {
            let t = &c["today"];
            let what = format!("{file}: {}", c["name"]);
            match frame_of(&c["typed"]).kind {
                Some(frame::Kind::Command(f)) => {
                    let job = command_of(&f).unwrap();
                    assert_eq!((job.id, job.kind.as_str()), (t["id"].as_i64().unwrap(), t["kind"].as_str().unwrap()));
                    assert_eq!(job.machine.as_deref(), t["machine"].as_str(), "{what}");
                    assert_eq!(job.created_at, t["created_at"].as_f64(), "{what}");
                    assert_eq!(job.created_by.as_deref(), t["created_by"].as_str(), "{what}");
                    let (_, member) = c["typed"]["command"]["params"].as_object().unwrap().iter().next().unwrap();
                    assert_eq!(&job.params, member, "{what}");
                    let made = crate::jobparams::params_pb(&job.kind, &t["params"]).unwrap();
                    assert_eq!(crate::jobparams::params_of(&made), job.params, "{what}");
                    read += 1;
                }
                Some(frame::Kind::Cancel(f)) => {
                    assert_eq!(cancel_of(&f), t["id"].as_i64(), "{what}");
                    read += 1;
                }
                _ => {}
            }
        }
        assert_eq!(read, 3, "core's commands and cancel");
        let f = pb::CancelFrame { job: id!(JobRef, "job_x".into()).into(), ..Default::default() };
        assert_eq!(cancel_of(&f), None);
        // welcome's durations in seconds
        let Some(frame::Kind::NodeWelcome(w)) = frame_of(&case("welcome.json", "node")["typed"]).kind else {
            panic!("a node's welcome")
        };
        assert_eq!(secs(&w.ping), 20.0);
    }

    #[test]
    fn the_unknown_is_skipped_and_the_wrong_refused() {
        for v in [
            json!({"t": "hologram", "id": 1}),
            json!({"t": "term_ctl", "id": "term_7", "op": "teleport"}),
            json!({"t": "pane", "id": "pane_12", "seq": 1, "op": "teleport"}),
            json!({"t": "pane_ctl", "id": "pane_12", "op": "teleport"}),
            // a JSON Patch: gone at the switch (TYPES-12), edit is the only way
            json!({"t": "pane", "id": "pane_12", "seq": 1, "op": "patch", "patch": [{"op": "remove", "path": "/b/x"}]}),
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
        // an enum value too, with the rest of the frame kept (TYPES-22)
        let f = read(r#"{"paneCtl":{"pane":{"id":"pane_12"},"opened":{"format":"PANE_FORMAT_HOLOGRAM","title":"T","glow":1}}}"#)
            .expect("it reads");
        let Some(frame::Kind::PaneCtl(p)) = f.kind else { panic!("a pane_ctl: {f:?}") };
        let Some(pane_ctl_frame::Op::Opened(o)) = p.op.as_ref() else { panic!("opened: {p:?}") };
        assert_eq!((o.title.as_str(), o.format.to_i32()), ("T", 0));
        assert_eq!(p.pane.as_option().map(|i| i.id.as_str()), Some("pane_12"));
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
        let call = Call { id: 1, method: "POST", path: "/mcp", query: &query, headers: &headers, body: Some(&raw) };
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
    fn a_sets_blocks_are_blocks_protos() {
        let v = json!({"t": "pane", "id": "pane_12", "seq": 3, "op": "set", "blocks": [
            {"name": "h", "text": {"markdown": "PR 42", "heading": {"level": 2, "subtitle": "merged"}}},
            {"name": "s", "chart": {"type": "TYPE_STAT", "title": "Tests", "data": {"columns": ["value"], "rows": [["1584/0"]]}}}]});
        let f = typed(&v).unwrap();
        let Some(frame::Kind::Pane(p)) = &f.kind else { panic!("a pane frame") };
        let Some(pane_frame::Op::Set(s)) = &p.op else { panic!("a set") };
        assert_eq!(s.blocks.len(), 2);
        assert_eq!(s.blocks[0].name.as_deref(), Some("h"));
        assert!(alike(&today(&f).unwrap(), &v), "written back as it came");
        // a block that isn't an object: the frame isn't one
        let v = json!({"t": "pane", "id": "pane_12", "seq": 3, "op": "set", "blocks": ["text"]});
        assert_eq!(typed(&v), None);
    }

    #[test]
    fn a_job_id_that_isnt_a_number_isnt_written() {
        let f = pb::Frame {
            kind: Some(pb::CancelFrame { job: id!(JobRef, "job_x".into()).into(), ..Default::default() }.into()),
            ..Default::default()
        };
        assert_eq!(today(&f), None);
    }
}
