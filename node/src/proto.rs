//! The stream's frames (docs/dev/stream.md, protocol 1) and the local socket's lines.
//!
//! Bodies stay as raw JSON (`RawValue`) on their way through the node: a tool call's arguments
//! and answers are read by core and by the session, never by the node, so it neither parses nor
//! re-encodes them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

/// The stream protocol this node speaks.
pub const PROTOCOL: u32 = 1;

/// The node's own version, sent in `hello`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Headers a call may carry (stream.md, "call and reply"). Core drops any others; the node drops
/// them first, so nothing else a session sends ever leaves the machine.
pub const ALLOWED_HEADERS: &[&str] = &[
    "authorization",
    "x-mb-session",
    "x-mb-machine",
    "accept",
    "content-type",
    "mcp-protocol-version",
    "mcp-session-id",
];

/// Lower-cases header names and keeps the allowed ones only.
pub fn allowed_headers<I, K, V>(headers: I) -> BTreeMap<String, String>
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: Into<String>,
{
    headers
        .into_iter()
        .filter_map(|(k, v)| {
            let k = k.as_ref().to_ascii_lowercase();
            ALLOWED_HEADERS.contains(&k.as_str()).then(|| (k, v.into()))
        })
        .collect()
}

/// An extension the node runs, and its state (docs/dev/extensions.md). None yet.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Extension {
    pub id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub state: String,
    /// Its sections for Today, from its manifest's `[[today]]` (docs/dev/today.md); left out when none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub today: Vec<TodaySection>,
}

/// A section an extension adds to Today: one of its blocks panes (`pane`), opened on `target`. Core
/// calls it `ext:<extension>/<id>`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TodaySection {
    pub id: String,
    pub title: String,
    pub pane: String,
    pub target: Value,
}

/// What the node takes: sent in `hello`, and in `update` when it changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Offer {
    pub kinds: Vec<String>,
    pub extensions: Vec<Extension>,
    /// The coding clients installed here (clients.rs), which its agents can run on. Always sent, so core tells a node
    /// with none from one from before it reported them.
    pub clients: Vec<crate::clients::Installed>,
}

#[derive(Serialize)]
pub struct Hello<'a> {
    pub t: &'static str,
    pub protocol: u32,
    pub node: &'a str,
    pub machine: &'a str,
    pub version: &'a str,
    pub kinds: &'a [String],
    pub extensions: &'a [Extension],
    pub clients: &'a [crate::clients::Installed],
}

impl<'a> Hello<'a> {
    pub fn new(node: &'a str, machine: &'a str, offer: &'a Offer) -> Self {
        Hello {
            t: "hello",
            protocol: PROTOCOL,
            node,
            machine,
            version: VERSION,
            kinds: &offer.kinds,
            extensions: &offer.extensions,
            clients: &offer.clients,
        }
    }
}

/// What the node takes changed, without reconnecting.
#[derive(Serialize)]
pub struct Update<'a> {
    pub t: &'static str,
    pub kinds: &'a [String],
    pub extensions: &'a [Extension],
    pub clients: &'a [crate::clients::Installed],
}

impl<'a> Update<'a> {
    pub fn new(offer: &'a Offer) -> Self {
        Update { t: "update", kinds: &offer.kinds, extensions: &offer.extensions, clients: &offer.clients }
    }
}

/// One request to core's HTTP API, carried on the stream.
#[derive(Serialize)]
pub struct Call<'a> {
    pub t: &'static str,
    pub id: u64,
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a Map<String, Value>,
    pub headers: &'a BTreeMap<String, String>,
    pub body: Option<&'a RawValue>,
}

/// Every frame core sends, flattened: `t` says which fields mean something.
#[derive(Deserialize, Debug, Default)]
pub struct Incoming {
    pub t: String,
    // reply: the call's id; command: the request's id in core's log
    #[serde(default)]
    pub id: Option<i64>,
    // reply
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub body: Option<Box<RawValue>>,
    // command
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub params: Option<Value>,
    #[serde(default)]
    pub machine: Option<String>,
    // command: when core logged it, in unix seconds
    #[serde(default)]
    pub created_at: Option<f64>,
    // command: the member who asked (an agent's share_file is posted as that agent)
    #[serde(default)]
    pub created_by: Option<String>,
    // welcome
    #[serde(default)]
    pub protocol: Option<u32>,
    #[serde(default)]
    pub core: Option<String>,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub ping: Option<f64>,
    /// How long core holds a dropped node's panes for it to claim back (`pane_ctl {op: "resume"}`), in
    /// seconds; none from a core that doesn't (pane resume, thread 6216 [6278])
    #[serde(default)]
    pub pane_resume: Option<f64>,
    /// How long core holds a dropped node's terminals for it to claim back (`term_ctl {op: "resume"}`), in
    /// seconds; none from a core that doesn't (docs/dev/terminals.md, Resume)
    #[serde(default)]
    pub term_resume: Option<f64>,
    // error
    #[serde(default)]
    pub error: Option<String>,
}

/// A job from core's request log.
#[derive(Debug, Clone)]
pub struct Command {
    pub id: i64,
    pub kind: String,
    pub params: Value,
    pub machine: Option<String>,
    /// when core logged it, in unix seconds (core's `created_at`), when core says
    pub created_at: Option<f64>,
    /// who asked (core's `created_by`, a handle), when core says
    pub created_by: Option<String>,
}

/// What core asks of the node's jobs.
#[derive(Debug, Clone)]
pub enum Order {
    /// A job, now this node's.
    Run(Command),
    /// Someone cancelled one of this node's jobs: stop it.
    Cancel(i64),
}

/// One line a session's MCP server writes to the local socket.
#[derive(Deserialize)]
pub struct LocalRequest {
    #[serde(default)]
    pub id: Option<Box<RawValue>>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<Box<RawValue>>,
    /// Not a call: change what the node takes (`pointman-node update`), sent to core as `update`.
    #[serde(default)]
    pub update: Option<OfferChange>,
}

/// A change to what the node takes; a field left out stays as it is.
#[derive(Deserialize, Serialize, Debug, Default)]
pub struct OfferChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Vec<Extension>>,
    /// The node's own look at its clients (clients.rs), never a socket's word.
    #[serde(skip)]
    pub clients: Option<Vec<crate::clients::Installed>>,
}

/// The node's answer to one socket line. `error` is set when the node itself couldn't get an
/// answer from core (the stream was down, or dropped mid-call); `status` is then 5xx.
#[derive(Serialize, Deserialize, Debug)]
pub struct LocalReply<I, B> {
    pub id: I,
    pub status: u16,
    pub body: Option<B>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_are_lowercased_and_filtered() {
        let got = allowed_headers([
            ("Authorization", "Bearer s"),
            ("X-MB-Session", "abc"),
            ("Cookie", "c"),
            ("x-evil", "no"),
            ("MCP-Protocol-Version", "2025-06-18"),
        ]);
        let keys: Vec<_> = got.keys().map(String::as_str).collect();
        assert_eq!(keys, ["authorization", "mcp-protocol-version", "x-mb-session"]);
        assert_eq!(got["authorization"], "Bearer s");
    }

    #[test]
    fn hello_and_update_match_the_doc() {
        let offer = Offer { kinds: vec!["node_ping".to_string()], ..Default::default() };
        let v: Value = serde_json::to_value(Hello::new("studio", "studio", &offer)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"t": "hello", "protocol": 1, "node": "studio", "machine": "studio",
                               "version": VERSION, "kinds": ["node_ping"], "extensions": [], "clients": []})
        );
        let offer = Offer {
            kinds: vec!["node_ping".into(), "resolve_render".into()],
            extensions: vec![Extension {
                id: "resolve".into(),
                version: "1.0.0".into(),
                state: "running".into(),
                today: vec![],
            }],
            clients: vec![crate::clients::Installed {
                id: "codex".into(),
                version: "0.154.0".into(),
                how: "pointman".into(),
            }],
        };
        let v: Value = serde_json::to_value(Update::new(&offer)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"t": "update", "kinds": ["node_ping", "resolve_render"],
                               "extensions": [{"id": "resolve", "version": "1.0.0", "state": "running"}],
                               "clients": [{"id": "codex", "version": "0.154.0", "how": "pointman"}]})
        );
        let section = TodaySection {
            id: "accounts".into(),
            title: "Accounts".into(),
            pane: "accounts".into(),
            target: serde_json::json!({}),
        };
        let offer = Offer {
            kinds: vec![],
            extensions: vec![Extension {
                id: "rota".into(),
                version: "0.9.1".into(),
                state: "running".into(),
                today: vec![section],
            }],
            ..Default::default()
        };
        let v: Value = serde_json::to_value(Update::new(&offer)).unwrap();
        assert_eq!(
            v["extensions"][0]["today"],
            serde_json::json!([{"id": "accounts", "title": "Accounts", "pane": "accounts", "target": {}}])
        );
    }

    #[test]
    fn call_carries_the_body_untouched() {
        let body = RawValue::from_string(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#.into()).unwrap();
        let headers = allowed_headers([("Accept", "application/json")]);
        let query = Map::new();
        let s = serde_json::to_string(&Call {
            t: "call",
            id: 7,
            method: "POST",
            path: "/mcp",
            query: &query,
            headers: &headers,
            body: Some(&body),
        })
        .unwrap();
        assert_eq!(
            s,
            r#"{"t":"call","id":7,"method":"POST","path":"/mcp","query":{},"headers":{"accept":"application/json"},"body":{"jsonrpc":"2.0","id":3,"method":"tools/list"}}"#
        );
    }

    #[test]
    fn incoming_reply_keeps_raw_body() {
        let f: Incoming =
            serde_json::from_str(r#"{"t":"reply","id":7,"status":200,"body":{"ok": true, "n": [1,2]}}"#).unwrap();
        assert_eq!(f.t, "reply");
        assert_eq!(f.id, Some(7));
        assert_eq!(f.status, Some(200));
        assert_eq!(f.body.unwrap().get(), r#"{"ok": true, "n": [1,2]}"#);
    }

    #[test]
    fn incoming_text_and_null_bodies() {
        let f: Incoming = serde_json::from_str(r#"{"t":"reply","id":1,"status":202,"body":""}"#).unwrap();
        assert_eq!(f.body.unwrap().get(), r#""""#);
        let f: Incoming = serde_json::from_str(r#"{"t":"reply","id":1,"status":202,"body":null}"#).unwrap();
        assert!(f.body.is_none());
        let f: Incoming = serde_json::from_str(r#"{"t":"reply","id":1,"status":204}"#).unwrap();
        assert!(f.body.is_none());
    }

    #[test]
    fn incoming_command_and_welcome() {
        let f: Incoming = serde_json::from_str(
            r#"{"t": "command", "id": 412, "kind": "node_ping", "params": {}, "machine": "studio",
                "created_at": 1791040000.25}"#,
        )
        .unwrap();
        assert_eq!((f.id, f.kind.as_deref(), f.machine.as_deref()), (Some(412), Some("node_ping"), Some("studio")));
        assert_eq!(f.created_at, Some(1791040000.25));
        let f: Incoming =
            serde_json::from_str(r#"{"t": "welcome", "protocol": 1, "core": "0.1.0", "node": "studio", "ping": 20}"#)
                .unwrap();
        assert_eq!((f.protocol, f.ping), (Some(1), Some(20.0)));
    }

    #[test]
    fn incoming_cancel() {
        let f: Incoming = serde_json::from_str(r#"{"t": "cancel", "id": 412}"#).unwrap();
        assert_eq!((f.t.as_str(), f.id), ("cancel", Some(412)));
    }

    #[test]
    fn local_update_line() {
        let r: LocalRequest =
            serde_json::from_str(r#"{"id": 1, "update": {"kinds": ["node_ping", "rescan"]}}"#).unwrap();
        let u = r.update.unwrap();
        assert_eq!(u.kinds.unwrap(), ["node_ping", "rescan"]);
        assert!(u.extensions.is_none());
    }

    #[test]
    fn local_request_echoes_any_id() {
        let r: LocalRequest =
            serde_json::from_str(r#"{"id": "abc", "headers": {"X-MB-Session": "s"}, "body": {"jsonrpc": "2.0"}}"#)
                .unwrap();
        assert_eq!(r.id.unwrap().get(), r#""abc""#);
        assert_eq!(r.body.unwrap().get(), r#"{"jsonrpc": "2.0"}"#);
    }
}
