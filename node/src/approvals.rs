//! Acting as this machine's person, approved on their device (James, thread 10562 [11200]; option 1, [11215],
//! [11218]): no person token stays on a machine. A command that acts as you asks over the socket
//! (`person.ask`: its command line, what it does, each route it calls and how many calls at most). The node asks
//! core with its own token (`POST /v1/node/approvals`), core puts a card on the person's devices, and the node
//! waits for their answer. Once a device approves, the node passes that command's calls on (`person.call`), only
//! for the connection that asked and only until core's 2 minutes are up. When the connection closes, the node
//! tells core the command is done. Core checks every call against the card and records it there.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tokio::sync::watch;

use crate::stream::Stream;

pub const OPS: [&str; 2] = ["person.ask", "person.call"];

/// How often the node asks core whether the card was decided.
const TICK: Duration = Duration::from_secs(1);
/// The longest it waits: core gives a card 10 minutes.
const WAIT: Duration = Duration::from_secs(11 * 60);

/// One socket connection's card.
pub struct Conn {
    card: Mutex<Card>,
    closed: watch::Sender<bool>,
    tick: Duration,
    wait: Duration,
}

#[derive(Default)]
struct Card {
    /// One card per connection: a second ask is refused.
    asked: bool,
    /// Core's id for it, once core took the ask.
    id: Option<String>,
    approved: bool,
    /// Denied, expired, or ended: nothing more to tell core.
    over: bool,
}

impl Default for Conn {
    fn default() -> Self {
        Conn::with_times(TICK, WAIT)
    }
}

impl Conn {
    fn with_times(tick: Duration, wait: Duration) -> Self {
        Conn { card: Mutex::default(), closed: watch::Sender::new(false), tick, wait }
    }

    /// A socket line's answer if it's a `person.*` op, `{id, …}` or `{id, error}`; None for any other line.
    pub async fn answer(&self, line: &str, stream: &Stream, machine: &str) -> Option<String> {
        let v: Value = serde_json::from_str(line).ok()?;
        let op = v["op"].as_str().filter(|op| OPS.contains(op))?;
        let out = match op {
            "person.ask" => self.ask(&v, stream, machine).await,
            _ => self.call(&v, stream, machine).await,
        };
        let mut out = out.unwrap_or_else(|error| json!({ "error": error }));
        out["id"] = v["id"].clone();
        Some(out.to_string())
    }

    /// `{op: "person.ask", command, summary, routes: [{method, path}], limit}`: waits for the person's
    /// device, then `{approval, state: "approved", ends_at}`; `denied` or `expired` as the error, or why it couldn't
    /// ask.
    async fn ask(&self, v: &Value, stream: &Stream, machine: &str) -> Result<Value, String> {
        {
            let mut card = self.card.lock().unwrap();
            if card.asked {
                return Err("this connection has asked already: one card per command".into());
            }
            card.asked = true;
        }
        let command = v["command"].as_str().map(str::trim).filter(|c| !c.is_empty()).ok_or("no command")?;
        let routes = v["routes"].as_array().filter(|r| !r.is_empty()).ok_or("no routes")?;
        let body = json!({
            "machine": machine, "command": command, "summary": v["summary"].as_str().unwrap_or(""),
            "routes": routes, "limit": v["limit"],
        });
        let made = core(stream, "POST", "/v1/node/approvals", None, Some(&body)).await?;
        let id = made["id"].as_str().filter(|i| !i.is_empty()).ok_or("core gave the card no id")?.to_string();
        self.card.lock().unwrap().id = Some(id.clone());
        let path = format!("/v1/node/approvals/{id}");
        let mut closed = self.closed.subscribe();
        let started = Instant::now();
        let mut state = made;
        let mut failed = 0;
        loop {
            match state["state"].as_str().unwrap_or("") {
                "pending" => {}
                "approved" => {
                    self.card.lock().unwrap().approved = true;
                    return Ok(json!({"approval": id, "state": "approved", "ends_at": state["ends_at"]}));
                }
                s @ ("denied" | "expired") => {
                    self.card.lock().unwrap().over = true;
                    return Err(s.into());
                }
                s => {
                    self.card.lock().unwrap().over = true;
                    return Err(format!("core says the card is {s:?}"));
                }
            }
            if started.elapsed() >= self.wait {
                return Err("expired".into());
            }
            let ended = tokio::select! {
                _ = closed.wait_for(|c| *c) => true,
                _ = tokio::time::sleep(self.tick) => false,
            };
            if ended {
                // it may have ended while core was taking the ask: the card ends too
                self.end(stream, machine).await;
                return Err("the command ended".into());
            }
            // a moment the stream is down is waited out, as a card waits for its device; a minute of nothing
            // from core isn't
            match core(stream, "GET", &path, Some(machine), None).await {
                Ok(got) => (state, failed) = (got, 0),
                Err(e) if failed >= 60 => return Err(e),
                Err(_) => failed += 1,
            }
        }
    }

    /// `{op: "person.call", method, path, body?}` on the connection whose card was approved: core's
    /// `{status, body}`, or the code core refused it with (`not_on_card`, `limit_reached`, `expired`, …).
    async fn call(&self, v: &Value, stream: &Stream, machine: &str) -> Result<Value, String> {
        let id = {
            let card = self.card.lock().unwrap();
            match (&card.id, card.approved) {
                (Some(id), true) => id.clone(),
                _ => return Err("nothing approved on this connection: person.ask first".into()),
            }
        };
        let method = v["method"].as_str().ok_or("no method")?;
        let path = v["path"].as_str().ok_or("no path")?;
        let mut body = json!({"machine": machine, "method": method, "path": path});
        if !v["body"].is_null() {
            body["body"] = v["body"].clone();
        }
        let got = core(stream, "POST", &format!("/v1/node/approvals/{id}/calls"), None, Some(&body)).await?;
        Ok(json!({"status": got["status"], "body": got["body"]}))
    }

    /// The connection closed: a wait stops, and core hears the command is done, so its card ends early.
    pub async fn close(&self, stream: &Stream, machine: &str) {
        self.closed.send_replace(true);
        self.end(stream, machine).await;
    }

    /// Core hears the card is done, once, if core has it and it isn't over already.
    async fn end(&self, stream: &Stream, machine: &str) {
        let id = {
            let mut card = self.card.lock().unwrap();
            match (&card.id, card.over) {
                (Some(id), false) => {
                    let id = id.clone();
                    card.over = true;
                    id
                }
                _ => return,
            }
        };
        let path = format!("/v1/node/approvals/{id}/done");
        if let Err(e) = core(stream, "POST", &path, Some(machine), None).await {
            tracing::warn!("{path}: {e}");
        }
    }
}

/// One call to core as the node: its JSON, or why not (core's code and message when it refused).
async fn core(
    stream: &Stream,
    method: &str,
    path: &str,
    machine: Option<&str>,
    body: Option<&Value>,
) -> Result<Value, String> {
    let mut query = Map::new();
    if let Some(m) = machine {
        query.insert("machine".into(), json!(m));
    }
    let raw = body.map(serde_json::value::to_raw_value).transpose().map_err(|e| e.to_string())?;
    let reply = stream
        .call(method, path, &query, &BTreeMap::new(), raw.as_deref())
        .await
        .map_err(|e| e.message().to_string())?;
    let v: Value = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
    if reply.status >= 300 {
        let e = &v["error"];
        let said = e["message"].as_str().or(v["detail"].as_str()).unwrap_or("");
        return Err(match e["code"].as_str() {
            Some(code) if !said.is_empty() => format!("{code}: {said}"),
            Some(code) => code.to_string(),
            None if !said.is_empty() => format!("core refused it ({}): {said}", reply.status),
            None => format!("core refused it ({})", reply.status),
        });
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    type Calls = Arc<Mutex<Vec<Value>>>;

    /// Core over the stream, answering each call with the next of `answers`, and keeping each call's
    /// method, path, query and body.
    fn scripted_core(stream: &Arc<Stream>, answers: Vec<(u16, Value)>) -> Calls {
        let mut frames = stream.connect_for_test();
        let calls: Calls = Calls::default();
        let (s, seen) = (stream.clone(), calls.clone());
        tokio::spawn(async move {
            let mut answers = answers.into_iter();
            while let Some(frame) = frames.recv().await {
                let f: Value = serde_json::from_str(&frame).unwrap();
                if f["t"] != "call" {
                    continue;
                }
                seen.lock().unwrap().push(json!({
                    "call": format!("{} {}", f["method"].as_str().unwrap(), f["path"].as_str().unwrap()),
                    "query": f["query"], "body": f["body"],
                }));
                let (status, body) = answers.next().unwrap_or((500, json!({"error": {"message": "down"}})));
                s.answer_for_test(f["id"].as_u64().unwrap(), status, &body);
            }
        });
        calls
    }

    fn conn() -> Conn {
        Conn::with_times(Duration::from_millis(5), Duration::from_secs(5))
    }

    const ASK: &str = r#"{"id": 1, "op": "person.ask", "command": "pointman vault list", "summary": "List the workspace's secrets", "routes": [{"method": "GET", "path": "/v1/workspaces/{ws}/secrets"}], "limit": 1}"#;
    const CALL: &str = r#"{"id": 2, "op": "person.call", "method": "GET", "path": "/v1/workspaces/ws_1/secrets"}"#;

    fn said(out: Option<String>) -> Value {
        serde_json::from_str(&out.unwrap()).unwrap()
    }

    /// The whole of one command: asked, waited for, approved, its call passed on, and done once it closes.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_approved_card_passes_its_calls_on_until_it_closes() {
        let stream = Stream::new(crate::proto::Offer::default());
        let calls = scripted_core(
            &stream,
            vec![
                (201, json!({"id": "apr_12", "state": "pending", "expires_at": "x"})),
                (200, json!({"id": "apr_12", "state": "pending"})),
                (200, json!({"id": "apr_12", "state": "approved", "ends_at": "2026-10-15T08:02:00Z"})),
                (200, json!({"status": 200, "body": {"items": [{"name": "GH"}]}})),
                (204, Value::Null),
            ],
        );
        let c = conn();
        let other = r#"{"id": 9, "op": "node.health"}"#;
        assert_eq!(c.answer(other, &stream, "mac-m4").await, None, "not a person op");
        let got = said(c.answer(ASK, &stream, "mac-m4").await);
        assert_eq!(got, json!({"approval": "apr_12", "state": "approved", "ends_at": "2026-10-15T08:02:00Z", "id": 1}));
        let got = said(c.answer(CALL, &stream, "mac-m4").await);
        assert_eq!(got, json!({"status": 200, "body": {"items": [{"name": "GH"}]}, "id": 2}));
        c.close(&stream, "mac-m4").await;
        let calls = calls.lock().unwrap().clone();
        let names: Vec<&str> = calls.iter().map(|c| c["call"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "POST /v1/node/approvals",
                "GET /v1/node/approvals/apr_12",
                "GET /v1/node/approvals/apr_12",
                "POST /v1/node/approvals/apr_12/calls",
                "POST /v1/node/approvals/apr_12/done"
            ]
        );
        assert_eq!(
            calls[0]["body"],
            json!({"machine": "mac-m4", "command": "pointman vault list", "summary": "List the workspace's secrets",
                   "routes": [{"method": "GET", "path": "/v1/workspaces/{ws}/secrets"}], "limit": 1})
        );
        assert_eq!(calls[1]["query"], json!({"machine": "mac-m4"}));
        assert_eq!(
            calls[3]["body"],
            json!({"machine": "mac-m4", "method": "GET", "path": "/v1/workspaces/ws_1/secrets"})
        );
        assert_eq!((calls[4]["query"].clone(), calls[4]["body"].clone()), (json!({"machine": "mac-m4"}), Value::Null));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn denied_and_expired_cards_say_so_and_pass_nothing_on() {
        for end in ["denied", "expired"] {
            let stream = Stream::new(crate::proto::Offer::default());
            let calls = scripted_core(
                &stream,
                vec![(201, json!({"id": "apr_1", "state": "pending"})), (200, json!({"id": "apr_1", "state": end}))],
            );
            let c = conn();
            assert_eq!(said(c.answer(ASK, &stream, "studio").await), json!({"error": end, "id": 1}));
            assert_eq!(
                said(c.answer(CALL, &stream, "studio").await)["error"],
                "nothing approved on this connection: person.ask first"
            );
            c.close(&stream, "studio").await;
            assert_eq!(calls.lock().unwrap().len(), 2, "no call and no done after {end}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_card_per_connection_and_calls_only_after_approval() {
        let stream = Stream::new(crate::proto::Offer::default());
        let _calls = scripted_core(
            &stream,
            vec![
                (201, json!({"id": "apr_2", "state": "approved", "ends_at": "y"})),
                (
                    403,
                    json!({"error": {"code": "not_on_card", "message": "DELETE /v1/workspaces/ws_1/secrets/GH isn't on the card"}}),
                ),
            ],
        );
        let c = conn();
        assert_eq!(
            said(c.answer(CALL, &stream, "studio").await)["error"],
            "nothing approved on this connection: person.ask first"
        );
        assert_eq!(said(c.answer(ASK, &stream, "studio").await)["state"], "approved");
        assert_eq!(
            said(c.answer(ASK, &stream, "studio").await)["error"],
            "this connection has asked already: one card per command"
        );
        assert_eq!(
            said(c.answer(CALL, &stream, "studio").await)["error"],
            "not_on_card: DELETE /v1/workspaces/ws_1/secrets/GH isn't on the card"
        );
    }

    /// A command stopped while its card waits (^C): the wait ends at once and core hears it's done.
    #[tokio::test(flavor = "multi_thread")]
    async fn closing_while_waiting_ends_the_card() {
        let stream = Stream::new(crate::proto::Offer::default());
        let pending = (200, json!({"id": "apr_3", "state": "pending"}));
        let mut answers = vec![(201, json!({"id": "apr_3", "state": "pending"}))];
        answers.extend(std::iter::repeat_n(pending, 3));
        answers.push((204, Value::Null));
        let calls = scripted_core(&stream, answers);
        let c = Arc::new(Conn::with_times(Duration::from_millis(20), Duration::from_secs(60)));
        let asking = {
            let (c, s) = (c.clone(), stream.clone());
            tokio::spawn(async move { c.answer(ASK, &s, "studio").await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        c.close(&stream, "studio").await;
        let got = tokio::time::timeout(Duration::from_secs(2), asking).await.expect("the wait ends").unwrap();
        assert_eq!(said(got)["error"], "the command ended");
        let names: Vec<String> =
            calls.lock().unwrap().iter().map(|c| c["call"].as_str().unwrap().to_string()).collect();
        assert_eq!(names.last().unwrap(), "POST /v1/node/approvals/apr_3/done");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_ask_core_refuses_says_why() {
        let stream = Stream::new(crate::proto::Offer::default());
        let _calls = scripted_core(
            &stream,
            vec![(
                400,
                json!({"error": {"code": "invalid_request", "message": "POST /v1/admin/tokens can't be on a card"}}),
            )],
        );
        let c = conn();
        assert_eq!(
            said(c.answer(ASK, &stream, "studio").await)["error"],
            "invalid_request: POST /v1/admin/tokens can't be on a card"
        );
        let none = r#"{"id": 3, "op": "person.ask", "command": " ", "routes": []}"#;
        assert_eq!(said(conn().answer(none, &stream, "studio").await)["error"], "no command");
    }
}
