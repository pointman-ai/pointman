//! The node's log lines in Grafana too (James, thread 2318 [4610]: log views like Spark's). A tracing
//! layer keeps the INFO-and-up lines (the newest few thousand), and once core says it passes telemetry on
//! (`GET /v1/node/otlp`), they go to it every few seconds as OTLP/HTTP JSON (`POST /v1/node/otlp/v1/logs`),
//! which core forwards with its own credentials, as it does the Python node's traces: a node never holds
//! the Grafana key. Each line carries its target, so Loki can tell `pointman::runs` from `pointman::stream`.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::Context;

use crate::stream::Stream;

/// At most this many lines wait to be sent: the oldest go first when core can't take them.
const KEEP: usize = 5000;
/// How many go in one request.
const BATCH: usize = 1000;
const EVERY: Duration = Duration::from_secs(5);
/// How often a node whose core doesn't pass telemetry on asks again.
const ASK_AGAIN: Duration = Duration::from_secs(600);

struct Line {
    at_ns: u128,
    level: Level,
    target: String,
    message: String,
}

fn buffer() -> &'static Mutex<VecDeque<Line>> {
    static BUFFER: OnceLock<Mutex<VecDeque<Line>>> = OnceLock::new();
    BUFFER.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// The layer that keeps the lines (INFO and up; this module's own are left out, so a failed send
/// doesn't feed itself).
pub struct Keep;

impl<S: Subscriber> tracing_subscriber::Layer<S> for Keep {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        if *meta.level() > Level::INFO || meta.target().starts_with(module_path!()) {
            return;
        }
        let mut text = Text::default();
        event.record(&mut text);
        let at_ns = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let mut b = buffer().lock().unwrap();
        if b.len() >= KEEP {
            b.pop_front();
        }
        b.push_back(Line { at_ns, level: *meta.level(), target: meta.target().to_string(), message: text.0 });
    }
}

/// An event's message, then its other fields as `key=value`, as the console shows them.
#[derive(Default)]
struct Text(String);

impl Visit for Text {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let rest = std::mem::take(&mut self.0);
            let _ = write!(self.0, "{value:?}");
            self.0.push_str(&rest);
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0.insert_str(0, value);
        } else {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }
}

fn severity(level: Level) -> (u8, &'static str) {
    match level {
        Level::ERROR => (17, "ERROR"),
        Level::WARN => (13, "WARN"),
        Level::INFO => (9, "INFO"),
        Level::DEBUG => (5, "DEBUG"),
        Level::TRACE => (1, "TRACE"),
    }
}

fn attr(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

/// OTLP/HTTP JSON for these lines, from this machine's node.
fn otlp(lines: &[Line], machine: &str) -> Value {
    let records: Vec<Value> = lines
        .iter()
        .map(|l| {
            let (number, text) = severity(l.level);
            json!({"timeUnixNano": l.at_ns.to_string(), "severityNumber": number, "severityText": text,
                   "body": {"stringValue": l.message}, "attributes": [attr("target", &l.target)]})
        })
        .collect();
    json!({"resourceLogs": [{
        "resource": {"attributes": [attr("service.name", "pointman-node"), attr("host.name", machine),
                                    attr("service.version", crate::proto::VERSION), attr("node", "rust")]},
        "scopeLogs": [{"scope": {"name": "pointman.node"}, "logRecords": records}],
    }]})
}

pub(crate) async fn call(stream: &Stream, method: &str, path: &str, body: Option<&Value>) -> Option<(u16, Value)> {
    let raw = body.map(|b| serde_json::value::to_raw_value(b).expect("a log batch always encodes"));
    let mut headers = std::collections::BTreeMap::new();
    if body.is_some() {
        headers.insert("content-type".to_string(), "application/json".to_string());
    }
    let r = stream.call(method, path, &Map::new(), &headers, raw.as_deref()).await.ok()?;
    let v = r.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
    Some((r.status, v))
}

/// Sends the kept lines to core while it passes telemetry on.
pub fn start(stream: Arc<Stream>, machine: String) {
    tokio::spawn(async move {
        loop {
            let on = matches!(call(&stream, "GET", "/v1/node/otlp", None).await, Some((200, v)) if v["on"] == true);
            if !on {
                buffer().lock().unwrap().clear(); // nowhere to send them: don't keep them for later
                tokio::time::sleep(ASK_AGAIN).await;
                continue;
            }
            loop {
                tokio::time::sleep(EVERY).await;
                let batch: Vec<Line> = {
                    let mut b = buffer().lock().unwrap();
                    let n = b.len().min(BATCH);
                    b.drain(..n).collect()
                };
                if batch.is_empty() {
                    continue;
                }
                match call(&stream, "POST", "/v1/node/otlp/v1/logs", Some(&otlp(&batch, &machine))).await {
                    Some((s, _)) if s < 300 => {}
                    Some((404, _)) => break, // core stopped passing telemetry on: ask again later
                    _ => {}                  // a dropped batch: the next ones still go
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_go_as_otlp_json_with_their_level_and_target() {
        let lines = vec![
            Line {
                at_ns: 1_700_000_000_000_000_000,
                level: Level::INFO,
                target: "pointman::runs".into(),
                message: "run 5 done".into(),
            },
            Line {
                at_ns: 1_700_000_001_000_000_000,
                level: Level::WARN,
                target: "pointman::stream".into(),
                message: "reconnecting".into(),
            },
        ];
        let v = otlp(&lines, "mac-m4");
        let res = &v["resourceLogs"][0];
        assert!(res["resource"]["attributes"].as_array().unwrap().contains(&attr("service.name", "pointman-node")));
        assert!(res["resource"]["attributes"].as_array().unwrap().contains(&attr("host.name", "mac-m4")));
        let recs = res["scopeLogs"][0]["logRecords"].as_array().unwrap();
        assert_eq!(recs[0]["timeUnixNano"], "1700000000000000000"); // a string, as OTLP's JSON has 64-bit numbers
        assert_eq!((recs[0]["severityText"].as_str(), recs[0]["severityNumber"].as_u64()), (Some("INFO"), Some(9)));
        assert_eq!(recs[1]["severityText"], "WARN");
        assert_eq!(recs[1]["body"]["stringValue"], "reconnecting");
        assert_eq!(recs[0]["attributes"][0], attr("target", "pointman::runs"));
    }

    #[test]
    fn the_layer_keeps_info_and_up_but_not_its_own() {
        use tracing_subscriber::layer::SubscriberExt;
        buffer().lock().unwrap().clear();
        let sub = tracing_subscriber::registry().with(Keep);
        tracing::subscriber::with_default(sub, || {
            tracing::info!(target: "pointman::runs", run = 5, "run done");
            tracing::debug!(target: "pointman::runs", "too chatty");
            tracing::warn!(target: "pointman::logs", "my own");
        });
        let b = buffer().lock().unwrap();
        let got: Vec<(&str, &str)> = b.iter().map(|l| (l.target.as_str(), l.message.as_str())).collect();
        assert_eq!(got, [("pointman::runs", "run done run=5")]);
    }
}
