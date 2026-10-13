//! The node's Needs you records (docs/dev/needs-you.md; James, thread 7940 [9134]; MB-413): what its reporters
//! raise through needlink.rs (its shells' OSC 7501, its agents' sessions' hooks), kept by key under this machine,
//! and sent to core as the node's whole set (`PUT /v1/node/needs`) whenever it changes. Core shows each to the
//! people it's for: a terminal's to whoever opened it, an agent session's to its person.
//!
//! Each set carries this process's incarnation (when it started) and a rev counting up from 1, so core can tell
//! a set that came late, or one from a process this one replaced, from a newer one.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use tokio::sync::Notify;
use tracing::{info, warn};

use crate::needlink::{NeedRecord, NeedSink};
use crate::stream::Stream;

/// The records a node sends, all told (core's limit for a node's set): past it, the rest wait their turn.
pub const MAX_SENT: usize = 1024;
/// The records it keeps, all told: a runaway reporter's past this are let go.
pub const MAX_HELD: usize = 4 * MAX_SENT;
/// Kinds core takes, with `blocked` only.
const KINDS: [&str; 5] = ["permission", "question", "auth", "setup", "decision"];
/// Between a change and its report, so a burst (a progress bar) goes as one: at most a report a second.
const SETTLE: Duration = Duration::from_secs(1);
/// After a report that didn't reach core.
const RETRY: Duration = Duration::from_secs(30);
/// The first set waits for the shells a node before this one left to be carried on (terminals.rs's adopt says
/// when, NeedSink::adopted), so it has what their programs said rather than clearing it for a moment. This is
/// only the net under that, should adopt never say (a bug): it's logged.
const START_AT_MOST: Duration = Duration::from_secs(300);
/// After one core didn't take all of (it refused a record, or the set): sent again, unchanged, in case what it
/// depended on has changed since (a person joined, the machine's token was bound).
const AGAIN: Duration = Duration::from_secs(300);

pub struct Needs {
    machine: String,
    stream: Arc<Stream>,
    held: Mutex<BTreeMap<String, NeedRecord>>,
    changed: Notify,
    /// What core last refused, to say so once rather than at each resend.
    refused: Mutex<String>,
    /// Whether the shells left by a node before this one are carried on.
    adopted: tokio::sync::watch::Sender<bool>,
    /// When this process started (unix ms), and its sets so far.
    incarnation: u64,
    rev: AtomicU64,
}

fn under(key: &str, prefix: &str) -> bool {
    key == prefix || key.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// A record as core takes it: under the machine; a kind only with blocked (an error's own word stays in its
/// title); a terminal's opening the terminal. Core fills in who it's for.
fn record_json(machine: &str, n: &NeedRecord) -> Value {
    let mut v = json!({"id": format!("{machine}/{}", n.key), "state": n.state, "title": n.title});
    if let Some(kind) = n.kind.as_deref().filter(|k| n.state == "blocked" && KINDS.contains(k)) {
        v["kind"] = json!(kind);
    }
    if let Some(app) = &n.app {
        v["app"] = json!(app);
    }
    if let Some(msg) = &n.msg {
        v["msg"] = json!(msg);
    }
    if let Some(term) = n.key.strip_prefix("terminals/").and_then(|rest| rest.split('/').next()) {
        v["action"] = json!({"label": "Open the terminal", "open": format!("pointman://terminal/{term}")});
    }
    v
}

impl NeedSink for Needs {
    fn set(&self, need: NeedRecord) {
        let changed = {
            let mut held = self.held.lock().unwrap();
            if held.get(&need.key) == Some(&need) {
                false
            } else if !held.contains_key(&need.key) && held.len() >= MAX_HELD {
                warn!("needs: {MAX_HELD} records held already; {} isn't kept", need.key);
                false
            } else {
                held.insert(need.key.clone(), need);
                true
            }
        };
        if changed {
            self.changed.notify_one();
        }
    }

    fn adopted(&self) {
        self.adopted.send_replace(true);
    }

    fn clear(&self, prefix: &str) {
        let changed = {
            let mut held = self.held.lock().unwrap();
            let before = held.len();
            held.retain(|k, _| !under(k, prefix));
            held.len() != before
        };
        if changed {
            self.changed.notify_one();
        }
    }
}

impl Needs {
    pub fn new(machine: String, stream: Arc<Stream>) -> Arc<Needs> {
        let incarnation = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        Arc::new(Needs {
            machine,
            stream,
            held: Mutex::default(),
            changed: Notify::new(),
            refused: Mutex::default(),
            adopted: tokio::sync::watch::Sender::new(false),
            incarnation,
            rev: AtomicU64::new(0),
        })
    }

    /// Reports the set once the shells left by a process before this one are carried on (NeedSink::adopted;
    /// what it had that's no longer so is gone), then whenever it changes.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move { me.run().await });
    }

    /// The whole set, as core takes it: the first MAX_SENT by key, the rest when there's room.
    pub fn records(&self) -> Vec<Value> {
        let held = self.held.lock().unwrap();
        if held.len() > MAX_SENT {
            warn!("needs: {} records; the first {MAX_SENT} go to core, the rest once there's room", held.len());
        }
        held.values().take(MAX_SENT).map(|n| record_json(&self.machine, n)).collect()
    }

    async fn run(self: Arc<Self>) {
        // what core has, as far as the node knows, and whether it took all of it
        let mut sent: Option<Vec<Value>> = None;
        let mut whole = true;
        let mut again = false;
        let mut adopted = self.adopted.subscribe();
        if tokio::time::timeout(START_AT_MOST, adopted.wait_for(|a| *a)).await.is_err() {
            warn!("needs: the shells from before weren't carried on in {} s; sending the set", START_AT_MOST.as_secs());
        }
        loop {
            let set = self.records();
            if again || sent.as_ref() != Some(&set) {
                match self.send(&set).await {
                    Ok(took) => {
                        sent = Some(set);
                        whole = took;
                    }
                    Err(e) => {
                        warn!("needs: reporting {} records to core: {e}; again in {} s", set.len(), RETRY.as_secs());
                        tokio::select! {
                            _ = tokio::time::sleep(RETRY) => {}
                            _ = self.changed.notified() => tokio::time::sleep(SETTLE).await,
                        }
                        continue;
                    }
                }
            }
            again = false;
            if whole {
                self.changed.notified().await;
            } else {
                tokio::select! {
                    _ = self.changed.notified() => {}
                    _ = tokio::time::sleep(AGAIN) => again = true,
                }
            }
            tokio::time::sleep(SETTLE).await;
        }
    }

    /// Whether core took all of it (Ok(false): it refused some records, or the set, or doesn't take records
    /// yet, and it's sent again later); Err when it didn't get there.
    async fn send(&self, set: &[Value]) -> Result<bool, String> {
        let rev = self.rev.fetch_add(1, Ordering::SeqCst) + 1;
        let body = json!({"incarnation": self.incarnation, "rev": rev, "records": set});
        let raw = serde_json::value::to_raw_value(&body).map_err(|e| e.to_string())?;
        let r = self
            .stream
            .call("PUT", "/v1/node/needs", &Map::new(), &BTreeMap::new(), Some(&raw))
            .await
            .map_err(|e| format!("{e:?}"))?;
        let refused = answer_of(r.status, r.body.as_ref().map(|b| b.get()))?;
        let mut last = self.refused.lock().unwrap();
        if refused != *last {
            if refused.is_empty() {
                info!("needs: core takes every record again");
            } else {
                warn!("needs: {refused}; sent again every {} min", AGAIN.as_secs() / 60);
            }
            *last = refused.clone();
        }
        Ok(refused.is_empty())
    }
}

/// What core's answer to a set says: Ok("") when it took all of it, else Ok(why) when it didn't (records or the
/// set refused, a stale set, an answer it can't read: each sent again later); Err when the set didn't get there.
fn answer_of(status: u16, body: Option<&str>) -> Result<String, String> {
    let short = |s: &str| s.chars().take(300).collect::<String>();
    match status {
        200..=299 => {
            let Some(a) = body.and_then(|b| serde_json::from_str::<Value>(b).ok()).filter(|a| a["refused"].is_array())
            else {
                return Ok(format!("core's answer isn't one the node can read: {}", short(body.unwrap_or(""))));
            };
            if a["stale"] == true {
                return Ok(format!(
                    "core has a newer set than this one (incarnation {}, rev {}): another node process, or this clock set back",
                    a["newer"]["incarnation"], a["newer"]["rev"]
                ));
            }
            let refused = a["refused"].as_array().expect("checked above");
            let mut said: Vec<String> = refused
                .iter()
                .take(10)
                .map(|x| {
                    format!(
                        "{}: {}",
                        short(x["id"].as_str().unwrap_or("a record")),
                        short(x["why"].as_str().unwrap_or("?"))
                    )
                })
                .collect();
            if refused.len() > 10 {
                said.push(format!("and {} more", refused.len() - 10));
            }
            Ok(if said.is_empty() { String::new() } else { format!("core left out {}", said.join("; ")) })
        }
        404 | 405 => Ok(format!("core doesn't take records yet ({status})")),
        400..=499 => Ok(format!("core refused the set ({status}): {}", short(body.unwrap_or("")))),
        s => Err(format!("core answered {s}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn need(key: &str, state: &'static str, kind: Option<&str>) -> NeedRecord {
        NeedRecord {
            key: key.into(),
            state,
            kind: kind.map(str::to_string),
            app: Some("cargo".into()),
            title: "cargo build in ~/src".into(),
            msg: None,
        }
    }

    fn needs() -> Arc<Needs> {
        Needs::new("mac-m4".into(), Stream::new(crate::proto::Offer::default()))
    }

    #[test]
    fn records_go_to_core_under_the_machine_in_its_shape() {
        let blocked = need("terminals/term_7/id/build", "blocked", Some("permission"));
        assert_eq!(
            record_json("mac-m4", &blocked),
            json!({"id": "mac-m4/terminals/term_7/id/build", "state": "blocked", "kind": "permission",
                   "app": "cargo", "title": "cargo build in ~/src",
                   "action": {"label": "Open the terminal", "open": "pointman://terminal/term_7"}})
        );
        // an error's own word isn't a kind core takes; a session's has no terminal to open
        let limit = record_json("mac-m4", &need("sessions/scout/limit", "error", Some("limit")));
        assert!(limit.get("kind").is_none() && limit.get("action").is_none(), "{limit}");
    }

    #[test]
    fn what_core_answered_is_read_whole() {
        assert_eq!(answer_of(200, Some(r#"{"refused": [], "stale": false}"#)), Ok(String::new()));
        // a long list of refusals is still read (it was cut before it was parsed, and read as "all taken")
        let many: Vec<Value> = (0..14)
            .map(|i| json!({"id": format!("mac-m4/terminals/term_{i}/id/{}", "x".repeat(80)), "why": "w".repeat(120)}))
            .collect();
        let body = json!({"refused": many, "stale": false}).to_string();
        assert!(body.len() > 600);
        let said = answer_of(200, Some(&body)).unwrap();
        assert!(said.starts_with("core left out mac-m4/terminals/term_0") && said.ends_with("and 4 more"), "{said}");
        // an answer it can't read isn't taken as all taken
        for bad in [None, Some(""), Some("{\"refused\": [tr"), Some("{}"), Some("[]")] {
            assert!(answer_of(200, bad).unwrap().starts_with("core's answer isn't"), "{bad:?}");
        }
        let stale = answer_of(200, Some(r#"{"refused": [], "stale": true, "newer": {"incarnation": 7, "rev": 3}}"#));
        assert!(stale.unwrap().contains("incarnation 7, rev 3"));
        assert!(answer_of(403, Some("{}")).unwrap().starts_with("core refused the set (403)"));
        assert!(answer_of(404, None).unwrap().contains("doesn't take records yet"));
        assert!(answer_of(502, None).is_err());
    }

    #[tokio::test]
    async fn past_the_cap_the_rest_wait_their_turn() {
        let n = needs();
        for i in 0..MAX_SENT + 5 {
            n.set(need(&format!("terminals/term_1/id/r{i:05}"), "done", None));
        }
        let first = n.records();
        assert_eq!(first.len(), MAX_SENT);
        assert_eq!(first[MAX_SENT - 1]["id"], format!("mac-m4/terminals/term_1/id/r{:05}", MAX_SENT - 1));
        // room again: the rest go
        n.clear("terminals/term_1/id/r00000");
        assert_eq!(n.records().last().unwrap()["id"], format!("mac-m4/terminals/term_1/id/r{:05}", MAX_SENT));
    }

    #[tokio::test]
    async fn set_replaces_and_clear_takes_everything_under_its_key() {
        let n = needs();
        n.set(need("terminals/term_7/root", "done", None));
        n.set(need("terminals/term_7/id/a", "error", None));
        n.set(need("terminals/term_70/root", "done", None));
        n.set(need("sessions/scout/permission", "blocked", Some("permission")));
        n.set(need("sessions/scout/permission", "blocked", Some("permission")));
        assert_eq!(n.records().len(), 4);
        n.clear("terminals/term_7");
        let ids: Vec<String> = n.records().iter().map(|v| v["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids, ["mac-m4/sessions/scout/permission", "mac-m4/terminals/term_70/root"]);
    }
}
