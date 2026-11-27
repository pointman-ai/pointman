//! What the node says on the stream (docs/dev/stream.md, protocol 2) and the local socket's lines. On the wire each is
//! stream.proto's Frame in the standard JSON (frames.rs).
//!
//! Bodies stay as raw JSON (`RawValue`) on their way through the node: a tool call's arguments
//! and answers are read by core and by the session, never by the node, so it neither parses nor
//! re-encodes them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

/// The stream protocol this node speaks: 2, stream.proto's frames in the standard JSON (TYPES-12); 1 was `{"t": …}`.
pub const PROTOCOL: u32 = 2;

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

/// What the node takes: sent in its hello, and in an update when it changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Offer {
    pub kinds: Vec<String>,
    pub extensions: Vec<Extension>,
    /// The coding harnesses installed here (harnesses.rs), which its agents can run on. Always sent, so core tells a node
    /// with none from one from before it reported them.
    pub harnesses: Vec<crate::harnesses::Installed>,
    /// Its node.toml and what keeping the machine awake comes to (nodesettings.rs, MB-782); None before the keeper's
    /// first look.
    pub report: Option<SettingsReport>,
}

/// What the node says of its machine's own settings (MB-782): NodeOffer's settings, settings_version and awake, which
/// core keeps as Node's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsReport {
    /// node.toml as NodeSettings; None when it can't be read (`awake` says why).
    pub settings: Option<crate::types::pointman::v1::NodeSettings>,
    /// The file's version (nodesettings::version).
    pub version: String,
    pub awake: Option<crate::types::pointman::v1::KeepAwakeStatus>,
}

/// The node's hello (NodeHelloFrame).
pub struct Hello<'a> {
    pub protocol: u32,
    pub node: &'a str,
    pub machine: &'a str,
    pub version: &'a str,
    pub kinds: &'a [String],
    pub extensions: &'a [Extension],
    pub harnesses: &'a [crate::harnesses::Installed],
    pub report: Option<&'a SettingsReport>,
    /// The calls it hosts now (VOICE-16): core ends its machine's other live calls.
    pub calls: Vec<String>,
    /// The run steps (workflow.run jobs) it holds now (FLOW-37): core fails its others, never sending one again.
    pub run_steps: Vec<i64>,
}

impl<'a> Hello<'a> {
    pub fn new(node: &'a str, machine: &'a str, offer: &'a Offer) -> Self {
        Hello {
            protocol: PROTOCOL,
            node,
            machine,
            version: VERSION,
            kinds: &offer.kinds,
            extensions: &offer.extensions,
            harnesses: &offer.harnesses,
            report: offer.report.as_ref(),
            calls: vec![],
            run_steps: vec![],
        }
    }
}

/// What the node takes, or says of its settings, changed, without reconnecting (UpdateFrame): the whole offer.
pub struct Update<'a> {
    pub kinds: &'a [String],
    pub extensions: &'a [Extension],
    pub harnesses: &'a [crate::harnesses::Installed],
    pub report: Option<&'a SettingsReport>,
}

impl<'a> Update<'a> {
    pub fn new(offer: &'a Offer) -> Self {
        Update {
            kinds: &offer.kinds,
            extensions: &offer.extensions,
            harnesses: &offer.harnesses,
            report: offer.report.as_ref(),
        }
    }
}

/// One request to core's HTTP API, carried on the stream (CallFrame).
pub struct Call<'a> {
    pub id: u64,
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a Map<String, Value>,
    pub headers: &'a BTreeMap<String, String>,
    pub body: Option<&'a RawValue>,
}

/// A job from core's request log.
#[derive(Debug, Clone)]
pub struct Command {
    pub id: i64,
    pub kind: String,
    /// Its kind's message in the standard JSON, as CommandFrame's JobParams holds it (jobparams::params_of): read with
    /// `jobparams::params::<ItsParams>`. An extension's own kind's is its object.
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

/// A change to what the node takes; a field left out stays as it is.
#[derive(Deserialize, Serialize, Debug, Default)]
pub struct OfferChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Vec<Extension>>,
    /// The node's own look at its harnesses (harnesses.rs), never a socket's word.
    #[serde(skip)]
    pub harnesses: Option<Vec<crate::harnesses::Installed>>,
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

    /// The node's own frames as they go out: stream.proto's, in the standard JSON (frames.rs).
    fn wire(kind: impl Into<crate::types::pointman::v1::frame::Kind>) -> Value {
        serde_json::to_value(crate::frames::frame(kind)).unwrap()
    }

    #[test]
    fn hello_and_update_match_the_doc() {
        use crate::types::pointman::v1::{NodeHelloFrame, UpdateFrame};
        let offer = Offer { kinds: vec!["node_ping".to_string()], ..Default::default() };
        assert_eq!(
            wire(NodeHelloFrame::from(&Hello::new("studio", "studio", &offer))),
            serde_json::json!({"nodeHello": {"protocol": 2, "node": "studio", "machine": {"name": "studio"},
                                             "version": VERSION, "offer": {"kinds": ["node_ping"]}}})
        );
        let offer = Offer {
            kinds: vec!["node_ping".into(), "resolve_render".into()],
            extensions: vec![Extension {
                id: "resolve".into(),
                version: "1.0.0".into(),
                state: "running".into(),
                today: vec![],
            }],
            harnesses: vec![crate::harnesses::Installed {
                id: "codex".into(),
                version: "0.154.0".into(),
                how: "pointman".into(),
            }],
            report: None,
        };
        assert_eq!(
            wire(UpdateFrame::from(&Update::new(&offer))),
            serde_json::json!({"update": {"offer": {"kinds": ["node_ping", "resolve_render"],
                               "extensions": [{"id": "resolve", "version": "1.0.0", "state": "running"}],
                               "harnesses": [{"id": "codex", "version": "0.154.0", "how": "pointman"}]}}})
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
        assert_eq!(
            wire(UpdateFrame::from(&Update::new(&offer)))["update"]["offer"]["extensions"][0]["today"],
            serde_json::json!([{"id": "accounts", "title": "Accounts", "pane": "accounts", "target": {}}])
        );
    }

    #[test]
    fn call_carries_the_body_untouched() {
        use crate::types::pointman::v1::CallFrame;
        let body = RawValue::from_string(r#"{"jsonrpc":"2.0", "id":3,"method":"tools/list"}"#.into()).unwrap();
        let headers = allowed_headers([("Accept", "application/json")]);
        let query = Map::new();
        let call = Call { id: 7, method: "POST", path: "/mcp", query: &query, headers: &headers, body: Some(&body) };
        assert_eq!(
            serde_json::to_string(&crate::frames::frame(CallFrame::from(&call))).unwrap(),
            r#"{"call":{"id":"7","method":"POST","path":"/mcp","query":{},"headers":{"accept":"application/json"},"body":"{\"jsonrpc\":\"2.0\", \"id\":3,\"method\":\"tools/list\"}"}}"#
        );
    }
}
