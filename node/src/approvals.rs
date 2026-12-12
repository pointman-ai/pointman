//! Acting as this machine's person, approved on their device (James, thread 10562 [11200]; option 1, [11215],
//! [11218]): no person token stays on a machine. A command that acts as you asks over the socket
//! (`person.ask`: its command line, what it does, each route it calls and how many calls at most). The node asks
//! core with its own token (`POST /v1/node/approvals`), core puts a card on the person's devices, and the node
//! waits for their answer. Once a device approves, the node passes that command's calls on (`person.call`), only
//! for the connection that asked and only until core's 2 minutes are up. When the connection closes, the node
//! tells core the command is done. Core checks every call against the card and records it there.
//!
//! A read card (`kind: "read"`, PT-5) is `pm`'s view reading your Needs you and DMs while it's open (PT-3 in core,
//! up to `lasts` seconds): GET routes and calls only, one live on this machine at a time, and only for `pm` in a
//! terminal that isn't an agent's (asker.rs, a first filter). The card names what asked, for you to check before you
//! approve (shipwright, thread 2800 [17302]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};

use crate::asker::Asker;
use crate::socketwire::{self, Line};
use crate::stream::Stream;
use crate::types::pointman::node::v1::{
    SocketFailure, SocketPersonAskAnswer, SocketPersonAskRequest, SocketPersonCallAnswer, SocketPersonCallRequest,
};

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
    /// The process that connected, as the socket saw it.
    peer: Option<i32>,
    /// This machine's one live read card, taken by the connection that has it.
    reading: Arc<AtomicBool>,
    /// Whether a read card may go to `peer`, and what to say asked (asker.rs).
    asker: fn(Option<i32>) -> Result<Asker, String>,
    /// The connection's own lines out, for a `pending` line before the answer (`tell_pending`, MB-1107).
    tell: Option<mpsc::UnboundedSender<String>>,
}

/// Every connection's view of this machine's read card.
fn reading() -> Arc<AtomicBool> {
    static ONE: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    ONE.get_or_init(|| Arc::new(AtomicBool::new(false))).clone()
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
    /// A read card: GET calls only.
    read: bool,
    /// It holds this machine's read card, until it ends.
    holds_reading: bool,
}

impl Conn {
    /// A connection from the process `peer` (the socket's peer credentials).
    pub fn from(peer: Option<i32>) -> Self {
        Conn { peer, reading: reading(), ..Conn::with_times(TICK, WAIT) }
    }

    fn with_times(tick: Duration, wait: Duration) -> Self {
        Conn {
            card: Mutex::default(),
            closed: watch::Sender::new(false),
            tick,
            wait,
            peer: None,
            reading: Arc::new(AtomicBool::new(false)),
            asker: crate::asker::for_read_card,
            tell: None,
        }
    }

    /// Lines it writes on the connection before an answer (a card's `pending`) go to `tx`.
    pub fn telling(self, tx: mpsc::UnboundedSender<String>) -> Self {
        Conn { tell: Some(tx), ..self }
    }

    /// A socket line's answer if it's a `person.*` op, `{id, …}` or `{id, error}`; None for any other line.
    pub async fn answer(&self, line: &str, stream: &Stream, machine: &str) -> Option<String> {
        let v: Value = serde_json::from_str(line).ok()?;
        let op = v["op"].as_str().filter(|op| OPS.contains(op))?;
        let out = match op {
            "person.ask" => match socketwire::read::<SocketPersonAskRequest>(line) {
                Ok(req) => self.ask(&req, &v["id"], stream, machine).await,
                Err(e) => Err(format!("not a person.ask: {e}")),
            },
            _ => match socketwire::read::<SocketPersonCallRequest>(line) {
                Ok(req) => self.call(&req, stream, machine).await,
                Err(e) => Err(format!("not a person.call: {e}")),
            },
        };
        let out = out.unwrap_or_else(|error| socketwire::answer(&SocketFailure { error, ..Default::default() }, &[]));
        Some(out.with_id(v["id"].clone()).to_json())
    }

    /// `{op: "person.ask", command, summary, routes: [{method, path}], limit}`, or a read card's
    /// `{…, kind: "read", lasts?}` and no limit: waits for the person's device, then `{approval, state: "approved",
    /// ends_at}`; `denied` or `expired` as the error, or why it couldn't ask.
    async fn ask(
        &self,
        v: &SocketPersonAskRequest,
        id: &Value,
        stream: &Stream,
        machine: &str,
    ) -> Result<Line, String> {
        {
            let mut card = self.card.lock().unwrap();
            if card.asked {
                return Err("this connection has asked already: one card per command".into());
            }
            card.asked = true;
        }
        let command = Some(v.command.trim()).filter(|c| !c.is_empty()).ok_or("no command")?;
        let routes: Vec<Value> = v.routes.iter().map(|r| json!({"method": r.method, "path": r.path})).collect();
        if routes.is_empty() {
            return Err("no routes".into());
        }
        let summary = v.summary.trim();
        let mut body = json!({"machine": machine, "command": command, "summary": summary, "routes": routes});
        match v.kind.as_deref().unwrap_or("command") {
            "command" => body["limit"] = json!(v.limit),
            "read" => {
                if routes.iter().any(|r| r["method"] != "GET") {
                    return Err("a read card only reads: every route on it is a GET".into());
                }
                let who = (self.asker)(self.peer)?;
                if self.reading.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                    return Err("this machine has a read card live already: quit the other view first".into());
                }
                {
                    let mut card = self.card.lock().unwrap();
                    (card.read, card.holds_reading) = (true, true);
                }
                let at = utc_now();
                body["kind"] = json!("read");
                if let Some(lasts) = v.lasts {
                    body["lasts"] = json!(lasts);
                }
                body["asker"] = json!({"command": who.command, "tty": who.tty, "pid": who.pid, "at": at});
            }
            other => return Err(format!("no kind of card called {other:?}: command or read")),
        }
        let tell = (v.tell_pending == Some(true)).then_some(id);
        let asked = self.wait_for(&body, tell, stream, machine).await;
        if asked.is_err() {
            self.let_go();
        }
        asked
    }

    /// Core takes the card (told on the connection first, as `pending` with the request's id `tell`, when asked),
    /// and the person's device decides it.
    async fn wait_for(
        &self,
        body: &Value,
        tell: Option<&Value>,
        stream: &Stream,
        machine: &str,
    ) -> Result<Line, String> {
        let made = core(stream, "POST", "/v1/node/approvals", None, Some(body)).await?;
        let id = made["id"].as_str().filter(|i| !i.is_empty()).ok_or("core gave the card no id")?.to_string();
        self.card.lock().unwrap().id = Some(id.clone());
        if let (Some(rid), Some(tx)) = (tell, &self.tell) {
            let pending = SocketPersonAskAnswer { approval: id.clone(), state: "pending".into(), ..Default::default() };
            let _ = tx.send(socketwire::answer(&pending, &[]).with_id(rid.clone()).to_json() + "\n");
        }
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
                    let done = SocketPersonAskAnswer {
                        approval: id,
                        state: "approved".into(),
                        ends_at: state["ends_at"].as_str().map(str::to_string),
                        ..Default::default()
                    };
                    return Ok(socketwire::answer(&done, &["ends_at"]));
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
    async fn call(&self, v: &SocketPersonCallRequest, stream: &Stream, machine: &str) -> Result<Line, String> {
        let id = {
            let card = self.card.lock().unwrap();
            match (&card.id, card.approved) {
                (Some(id), true) => id.clone(),
                _ => return Err("nothing approved on this connection: person.ask first".into()),
            }
        };
        let method = Some(v.method.as_str()).filter(|m| !m.is_empty()).ok_or("no method")?;
        let path = Some(v.path.as_str()).filter(|p| !p.is_empty()).ok_or("no path")?;
        if method != "GET" && self.card.lock().unwrap().read {
            return Err("a read card only reads: GET calls only".into());
        }
        let mut body = json!({"machine": machine, "method": method, "path": path});
        if let Some(sent) = v.body.as_deref().and_then(|b| serde_json::from_str::<Value>(b).ok()).filter(|b| !b.is_null()) {
            body["body"] = sent;
        }
        let got = core(stream, "POST", &format!("/v1/node/approvals/{id}/calls"), None, Some(&body)).await?;
        let said = SocketPersonCallAnswer {
            status: got["status"].as_i64().map(|s| s as i32),
            body: Some(got["body"].to_string()),
            ..Default::default()
        };
        Ok(socketwire::answer(&said, &["status"]))
    }

    /// The connection closed: a wait stops, and core hears the command is done, so its card ends early.
    pub async fn close(&self, stream: &Stream, machine: &str) {
        self.closed.send_replace(true);
        self.end(stream, machine).await;
        self.let_go();
    }

    /// This machine's read card is free again, if this connection held it.
    fn let_go(&self) {
        let mut card = self.card.lock().unwrap();
        if card.holds_reading {
            card.holds_reading = false;
            self.reading.store(false, Ordering::SeqCst);
        }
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

/// Now in UTC, ISO-8601 to the second.
fn utc_now() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, m, d) = crate::cli::profile::civil((t / 86_400) as i64);
    let (h, mi, s) = (t % 86_400 / 3600, t % 3600 / 60, t % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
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
                let f: Value = crate::stream::Stream::today_for_test(&frame);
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

    /// `tell_pending` (MB-1107): the card's id on the connection as soon as core has it, then the answer.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_card_asked_to_tell_says_pending_first() {
        let stream = Stream::new(crate::proto::Offer::default());
        let _calls = scripted_core(
            &stream,
            vec![
                (201, json!({"id": "apr_7", "state": "pending"})),
                (200, json!({"id": "apr_7", "state": "approved", "ends_at": "z"})),
            ],
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        let c = conn().telling(tx);
        let ask = ASK.replace(r#""limit": 1}"#, r#""limit": 1, "tell_pending": true}"#);
        let got = said(c.answer(&ask, &stream, "studio").await);
        assert_eq!(got["state"], "approved");
        let pending: Value = serde_json::from_str(rx.try_recv().unwrap().trim_end()).unwrap();
        assert_eq!(pending, json!({"approval": "apr_7", "state": "pending", "id": 1}));
        // not asked: nothing before the answer
        let (tx, mut rx) = mpsc::unbounded_channel();
        let _calls = scripted_core(&stream, vec![(201, json!({"id": "apr_8", "state": "approved", "ends_at": "z"}))]);
        assert_eq!(said(conn().telling(tx).answer(ASK, &stream, "studio").await)["state"], "approved");
        assert!(rx.try_recv().is_err());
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

    const READ: &str = r#"{"id": 4, "op": "person.ask", "kind": "read", "lasts": 43200, "command": "pm", "summary": "Let pm on mac-m4 read your Needs you and DMs until you quit.", "routes": [{"method": "GET", "path": "/v1/workspaces/{ws}/needs-you"}]}"#;

    fn yours(_: Option<i32>) -> Result<Asker, String> {
        Ok(Asker { pid: 4242, command: "pm".into(), tty: "ttys004".into() })
    }

    fn an_agents(_: Option<i32>) -> Result<Asker, String> {
        Err("an agent's session can't have a read card: only your own pm in a terminal can".into())
    }

    /// A read card from `pm` in a terminal of yours, sharing the machine's one read card with `reading`.
    fn reader(reading: &Arc<AtomicBool>) -> Conn {
        Conn { asker: yours, reading: reading.clone(), peer: Some(4242), ..conn() }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_card_names_its_asker_and_passes_only_gets() {
        let stream = Stream::new(crate::proto::Offer::default());
        let calls = scripted_core(
            &stream,
            vec![
                (201, json!({"id": "apr_7", "state": "approved", "ends_at": "2026-10-21T22:00:00Z"})),
                (200, json!({"status": 200, "body": []})),
                (204, Value::Null),
            ],
        );
        let reading = Arc::new(AtomicBool::new(false));
        let c = reader(&reading);
        assert_eq!(said(c.answer(READ, &stream, "mac-m4").await)["state"], "approved");
        assert!(reading.load(Ordering::SeqCst), "it holds the machine's read card");
        let post = r#"{"id": 5, "op": "person.call", "method": "POST", "path": "/v1/workspaces/ws_1/posts"}"#;
        assert_eq!(said(c.answer(post, &stream, "mac-m4").await)["error"], "a read card only reads: GET calls only");
        let get = r#"{"id": 6, "op": "person.call", "method": "GET", "path": "/v1/workspaces/ws_1/needs-you"}"#;
        assert_eq!(said(c.answer(get, &stream, "mac-m4").await)["status"], 200);
        c.close(&stream, "mac-m4").await;
        assert!(!reading.load(Ordering::SeqCst), "closing frees it");
        let calls = calls.lock().unwrap().clone();
        let names: Vec<&str> = calls.iter().map(|c| c["call"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["POST /v1/node/approvals", "POST /v1/node/approvals/apr_7/calls", "POST /v1/node/approvals/apr_7/done"]
        );
        let body = &calls[0]["body"];
        assert_eq!(
            (body["kind"].clone(), body["lasts"].clone(), body.get("limit")),
            (json!("read"), json!(43200), None)
        );
        // the asker goes as its own field, which core signs and the apps draw (PT-10), not into the summary
        assert_eq!(body["summary"], "Let pm on mac-m4 read your Needs you and DMs until you quit.");
        assert_eq!(
            (body["asker"]["command"].clone(), body["asker"]["tty"].clone(), body["asker"]["pid"].clone()),
            (json!("pm"), json!("ttys004"), json!(4242))
        );
        let at = body["asker"]["at"].as_str().unwrap();
        assert!(at.len() == 20 && at.ends_with('Z') && at.as_bytes()[10] == b'T', "{at}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_card_goes_to_no_agent_and_has_only_gets() {
        let stream = Stream::new(crate::proto::Offer::default());
        let calls = scripted_core(&stream, vec![]);
        let reading = Arc::new(AtomicBool::new(false));
        let c = Conn { asker: an_agents, ..reader(&reading) };
        assert!(said(c.answer(READ, &stream, "mac-m4").await)["error"].as_str().unwrap().contains("agent's session"));
        let writes = READ.replace(r#""method": "GET""#, r#""method": "POST""#);
        assert_eq!(
            said(reader(&reading).answer(&writes, &stream, "mac-m4").await)["error"],
            "a read card only reads: every route on it is a GET"
        );
        let odd = READ.replace(r#""kind": "read""#, r#""kind": "admin""#);
        assert!(said(reader(&reading).answer(&odd, &stream, "mac-m4").await)["error"]
            .as_str()
            .unwrap()
            .contains("no kind of card"));
        assert!(calls.lock().unwrap().is_empty(), "core heard none of them");
        assert!(!reading.load(Ordering::SeqCst));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_read_card_per_machine_at_a_time() {
        let stream = Stream::new(crate::proto::Offer::default());
        let _calls = scripted_core(
            &stream,
            vec![
                (201, json!({"id": "apr_8", "state": "approved", "ends_at": "z"})),
                (204, Value::Null),
                (201, json!({"id": "apr_9", "state": "pending"})),
                (200, json!({"id": "apr_9", "state": "denied"})),
                (201, json!({"id": "apr_10", "state": "approved", "ends_at": "z"})),
            ],
        );
        let reading = Arc::new(AtomicBool::new(false));
        let first = reader(&reading);
        assert_eq!(said(first.answer(READ, &stream, "mac-m4").await)["state"], "approved");
        assert_eq!(
            said(reader(&reading).answer(READ, &stream, "mac-m4").await)["error"],
            "this machine has a read card live already: quit the other view first"
        );
        first.close(&stream, "mac-m4").await;
        // a denied one frees it again at once
        assert_eq!(said(reader(&reading).answer(READ, &stream, "mac-m4").await)["error"], "denied");
        assert!(!reading.load(Ordering::SeqCst));
        assert_eq!(said(reader(&reading).answer(READ, &stream, "mac-m4").await)["state"], "approved");
    }
}
