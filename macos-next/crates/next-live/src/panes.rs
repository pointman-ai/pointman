//! What's done in a pane's blocks, sent to its extension and answered (`Board::pane_input`, `pane_answer`), as the
//! Swift app's PaneSession does (docs/dev/panes.md, "Frames"). Each input goes up the stream as a `pane` frame with
//! that pane's next `seq`; the node's answer comes back through core: the pane's content anew when it took it (`set`,
//! or an `edit`, after which this asks for the whole content with `resend`), `refused` and why when it didn't, or
//! `paneCtl closed` when the pane is gone. Core numbers inputs again on their way to the node, so an answer goes to the
//! pane's oldest waiting input, as Swift's does; no answer in time is a refusal too.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use next_board::{PaneAnswer, PaneInput, pb};
use serde_json::{Value, json};

use crate::{Shared, Want};

/// How long an input waits for its machine's answer.
#[cfg(not(test))]
pub(crate) const ANSWER_WITHIN: Duration = Duration::from_secs(20);
#[cfg(test)]
pub(crate) const ANSWER_WITHIN: Duration = Duration::from_millis(1500);

const NO_ANSWER: &str = "No answer from its machine.";
const NO_STREAM: &str = "Not connected to the board's stream, so it can't go.";
/// Swift's words for a refusal with no reason
const NOT_THROUGH: &str = "That didn't go through.";

/// What a pane's node owes this side, in the order this side sent it (the node answers in that order).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Owed {
    /// an input's answer: the content anew, or refused
    Input(u64),
    /// a `resend`'s `set`, which answers no input
    Resend,
}

/// The inputs sent from here and what came of them.
#[derive(Default)]
pub(crate) struct Inputs {
    /// the last ticket given
    last: u64,
    /// each pane's next `seq` up
    seq: HashMap<String, u64>,
    /// each pane's last `seq` heard from its node: an older or repeated frame is dropped, as Swift drops it
    heard: HashMap<String, u64>,
    answers: HashMap<u64, PaneAnswer>,
    owed: HashMap<String, VecDeque<Owed>>,
}

/// A stream frame's whole number: a string in protobuf's JSON, 0 left out.
fn number(v: &Value) -> Option<u64> {
    match v {
        Value::Null => Some(0),
        Value::String(s) => s.parse().ok(),
        other => other.as_u64(),
    }
}

/// Sends `input` up the stream for `pane`, if the stream is there and the pane is listed open; the ticket to ask by.
pub(crate) fn send(shared: &Arc<Shared>, pane: &str, input: PaneInput) -> Result<u64, String> {
    if shared.stream_gone.load(Ordering::Relaxed) {
        return Err(NO_STREAM.into());
    }
    match shared.state.lock().unwrap().panes.iter().find(|p| p.id.as_deref() == Some(pane)) {
        None => return Err(format!("There's no pane {pane} open here.")),
        Some(p) if p.state != pb::pane::State::STATE_OPEN => return Err("This pane isn't open now.".into()),
        Some(_) => {}
    }
    let mut guard = shared.inputs.lock().unwrap();
    let ins = &mut *guard;
    let seq = ins.seq.get(pane).copied().unwrap_or(0);
    // (sent while held, so the seqs and what's owed go in the order they went)
    if !shared.up.send(&json!({"pane": {"input": input.typed(), "pane": {"id": pane}, "seq": seq.to_string()}})) {
        return Err(NO_STREAM.into());
    }
    ins.seq.insert(pane.to_string(), seq + 1);
    ins.last += 1;
    let ticket = ins.last;
    ins.answers.insert(ticket, PaneAnswer::Waiting);
    ins.owed.entry(pane.to_string()).or_default().push_back(Owed::Input(ticket));
    drop(guard);
    let (weak, pane) = (Arc::downgrade(shared), pane.to_string());
    let _ = std::thread::Builder::new().name("live-pane-wait".into()).spawn(move || {
        std::thread::sleep(ANSWER_WITHIN);
        if let Some(shared) = weak.upgrade() {
            expire(&shared, &pane, ticket);
        }
    });
    Ok(ticket)
}

pub(crate) fn answer(shared: &Shared, ticket: u64) -> Option<PaneAnswer> {
    shared.inputs.lock().unwrap().answers.get(&ticket).cloned()
}

/// Still waiting when its time is up: refused, and a late answer goes to the next one.
fn expire(shared: &Shared, pane: &str, ticket: u64) {
    let mut guard = shared.inputs.lock().unwrap();
    let ins = &mut *guard;
    if ins.answers.get(&ticket) != Some(&PaneAnswer::Waiting) {
        return;
    }
    ins.answers.insert(ticket, PaneAnswer::Refused(NO_ANSWER.into()));
    if let Some(q) = ins.owed.get_mut(pane) {
        q.retain(|o| *o != Owed::Input(ticket));
    }
    drop(guard);
    shared.changed();
}

/// A `pane` or `paneCtl` frame from the stream.
pub(crate) fn heard(shared: &Shared, frame: &Value) {
    if let Some(f) = frame.get("pane") {
        pane_frame(shared, f);
    } else if let Some(f) = frame.get("paneCtl") {
        ctl_frame(shared, f);
    }
}

fn pane_frame(shared: &Shared, f: &Value) {
    let (Some(id), Some(seq)) = (f["pane"]["id"].as_str(), number(&f["seq"])) else { return };
    let mut guard = shared.inputs.lock().unwrap();
    let ins = &mut *guard;
    if ins.heard.get(id).is_some_and(|&last| seq <= last) {
        return;
    }
    ins.heard.insert(id.to_string(), seq);
    let q = ins.owed.entry(id.to_string()).or_default();
    if let Some(set) = f.get("set") {
        // the oldest waiting input's answer, or a resend's
        if let Some(Owed::Input(t)) = q.pop_front() {
            ins.answers.insert(t, PaneAnswer::Taken);
        }
        drop(guard);
        show(shared, id, set);
    } else if f.get("edit").is_some() {
        // ahead of a resend owed, it's the node's own change, not an answer
        if let Some(&Owed::Input(t)) = q.front() {
            q.pop_front();
            ins.answers.insert(t, PaneAnswer::Taken);
        }
        // edits aren't applied here: the whole content again, as a `set`, once
        if !q.contains(&Owed::Resend) && shared.up.send(&json!({"paneCtl": {"pane": {"id": id}, "resend": {}}})) {
            q.push_back(Owed::Resend);
        }
        drop(guard);
    } else if let Some(r) = f.get("refused") {
        let why = r["reason"].as_str().filter(|s| !s.is_empty()).unwrap_or(NOT_THROUGH);
        if let Some(Some(Owed::Input(t))) = q.iter().position(|o| matches!(o, Owed::Input(_))).map(|i| q.remove(i)) {
            ins.answers.insert(t, PaneAnswer::Refused(why.into()));
        }
        drop(guard);
    } else {
        return; // a page's file, or an input (not ours to hear)
    }
    shared.changed();
}

fn ctl_frame(shared: &Shared, f: &Value) {
    let Some(id) = f["pane"]["id"].as_str() else { return };
    if let Some(closed) = f.get("closed") {
        let reason = closed["reason"].as_str().unwrap_or("");
        let why = if reason.is_empty() { "This pane closed.".to_string() } else { format!("This pane closed: {reason}.") };
        let mut guard = shared.inputs.lock().unwrap();
        let ins = &mut *guard;
        for o in ins.owed.remove(id).unwrap_or_default() {
            if let Owed::Input(t) = o {
                ins.answers.insert(t, PaneAnswer::Refused(why.clone()));
            }
        }
        drop(guard);
        // its node gone: away, to be claimed again (Swift's); else closed. Core's list says which, again.
        let now = if reason == "node_gone" { pb::pane::State::STATE_AWAY } else { pb::pane::State::STATE_CLOSED };
        set_state(shared, id, now);
        shared.want(Want::Lists);
    } else if f.get("opened").is_some() {
        set_state(shared, id, pb::pane::State::STATE_OPEN);
    } else {
        return;
    }
    shared.changed();
}

fn set_state(shared: &Shared, id: &str, now: pb::pane::State) {
    if let Some(p) = shared.state.lock().unwrap().panes.iter_mut().find(|p| p.id.as_deref() == Some(id)) {
        p.state = now.into();
    }
}

/// The node's content anew (`set`): the pane's snapshot holds it now, and a pane still opening is open.
fn show(shared: &Shared, id: &str, set: &Value) {
    let mut st = shared.state.lock().unwrap();
    let Some(pane) = st.panes.iter_mut().find(|p| p.id.as_deref() == Some(id)) else { return };
    match with_content(pane, set) {
        Some(p) => *pane = p,
        None => eprintln!("pointman-next: pane {id}'s new content doesn't read as blocks or a board"),
    }
}

/// `pane` with `set` (PaneContent: `blocks`, or a `board`) as its snapshot's content.
fn with_content(pane: &pb::Pane, set: &Value) -> Option<pb::Pane> {
    let mut p = serde_json::to_value(pane).ok()?;
    let snap = &mut p["snapshot"];
    if let Some(o) = snap.as_object_mut() {
        o.remove("blocks");
        o.remove("board");
    }
    let format = match set.get("board") {
        Some(board) => {
            snap["board"] = board.clone();
            "PANE_FORMAT_BOARD"
        }
        None => {
            snap["blocks"] = set.get("blocks").cloned().unwrap_or_else(|| json!([]));
            "PANE_FORMAT_BLOCKS"
        }
    };
    if snap.get("format").is_none() {
        snap["format"] = json!(format);
    }
    if p.get("format").is_none() {
        p["format"] = json!(format);
    }
    if p["state"] == json!("STATE_OPENING") {
        p["state"] = json!("STATE_OPEN");
    }
    serde_json::from_value(p).ok()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Instant;

    use next_board::Board;
    use tungstenite::Message;

    use super::*;
    use crate::LiveBoard;

    /// Release 18's pane, open, with a checklist and a form (pane_6); Linear's, open (pane_7); one still opening (pane_8).
    fn panes() -> Value {
        json!({"panes": [
            {"id": "pane_6", "open": "release", "state": "STATE_OPEN", "format": "PANE_FORMAT_BLOCKS", "title": "Release 18",
             "snapshot": {"format": "PANE_FORMAT_BLOCKS", "blocks": [{"name": "h", "text": {"markdown": "Release 18"}}]}},
            {"id": "pane_7", "open": "board", "state": "STATE_OPEN", "title": "Linear"},
            {"id": "pane_8", "open": "board", "state": "STATE_OPENING"}]})
    }

    /// A stand-in core on one port: its /v1 routes answer `{}` but ListPanes (`panes()`); its stream welcomes the app
    /// (or, `refuse`d, closes with 4401 as core does for a token it turns down), hands up each frame the app sends, and
    /// sends down what's `say`d.
    struct Core {
        url: String,
        up: Receiver<Value>,
        down: Sender<String>,
        /// what ListPanes lists
        listed: Arc<Mutex<Value>>,
    }

    impl Core {
        fn new(refuse: bool) -> Core {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let (up_tx, up) = channel();
            let (down, down_rx) = channel::<String>();
            let down_rx = Arc::new(Mutex::new(down_rx));
            let listed = Arc::new(Mutex::new(panes()));
            let lists = listed.clone();
            std::thread::spawn(move || {
                for conn in listener.incoming() {
                    let Ok(conn) = conn else { continue };
                    let mut head = [0u8; 16];
                    let mut n = 0;
                    for _ in 0..100 {
                        n = conn.peek(&mut head).unwrap_or(0);
                        if n >= head.len() || n == 0 {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if head[..n].starts_with(b"GET /v1/stream") {
                        let (up_tx, down_rx) = (up_tx.clone(), down_rx.clone());
                        std::thread::spawn(move || stream(conn, up_tx, down_rx, refuse));
                    } else {
                        let lists = lists.clone();
                        std::thread::spawn(move || http(conn, &lists));
                    }
                }
            });
            Core { url, up, down, listed }
        }

        /// core closes `pane`: listed so from now on, and its apps told why
        fn close(&self, pane: &str, closed: Value) {
            for p in self.listed.lock().unwrap()["panes"].as_array_mut().unwrap() {
                if p["id"] == json!(pane) {
                    p["state"] = json!("STATE_CLOSED");
                }
            }
            self.say(json!({"paneCtl": {"pane": {"id": pane}, "closed": closed}}));
        }

        /// the next pane frame the app sent up (its others, `tracesHeld`, skipped)
        fn next_up(&self) -> Value {
            loop {
                let f = self.up.recv_timeout(Duration::from_secs(20)).expect("a frame up in time");
                if f.get("pane").is_some() || f.get("paneCtl").is_some() {
                    return f;
                }
            }
        }

        /// no more pane frames up, for a while
        fn nothing_up(&self) {
            let end = Instant::now() + Duration::from_millis(300);
            while let Ok(f) = self.up.recv_timeout(end.saturating_duration_since(Instant::now())) {
                assert!(f.get("pane").is_none() && f.get("paneCtl").is_none(), "nothing more went up: {f}");
            }
        }

        fn say(&self, frame: Value) {
            self.down.send(frame.to_string()).unwrap();
        }
    }

    fn stream(conn: TcpStream, up: Sender<Value>, down: Arc<Mutex<Receiver<String>>>, refuse: bool) {
        let Ok(mut ws) = tungstenite::accept(conn) else { return };
        let Ok(Message::Text(_hello)) = ws.read() else { return };
        if refuse {
            let _ = ws.close(Some(tungstenite::protocol::CloseFrame { code: 4401.into(), reason: "no".into() }));
            while ws.read().is_ok() {}
            return;
        }
        let welcome = json!({"appWelcome": {"protocol": 2, "core": "0.1.0", "app": "pointman-client", "cursor": {"id": "evt_1"}, "ping": "20s"}});
        if ws.send(Message::text(welcome.to_string())).is_err() {
            return;
        }
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(10))).unwrap();
        loop {
            match ws.read() {
                Ok(Message::Text(t)) => {
                    if up.send(serde_json::from_str(t.as_str()).unwrap()).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return,
            }
            let said: Vec<String> = std::iter::from_fn(|| down.lock().unwrap().try_recv().ok()).collect();
            for f in said {
                if ws.send(Message::text(f)).is_err() {
                    return;
                }
            }
        }
    }

    fn http(mut conn: TcpStream, listed: &Mutex<Value>) {
        let mut buf = vec![];
        let mut chunk = [0u8; 4096];
        let head = loop {
            let n = conn.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..i]).to_string();
                let want: usize = head
                    .lines()
                    .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                    .unwrap_or(0);
                while buf.len() < i + 4 + want {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                break head;
            }
        };
        let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
        let route = path.split('?').next().unwrap_or("");
        let out = if route == "/v1/me" {
            json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})
        } else if route.ends_with("/panes") {
            listed.lock().unwrap().clone()
        } else {
            json!({})
        }
        .to_string();
        let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A live board on a stand-in core, its panes listed.
    fn open() -> (Core, LiveBoard) {
        let core = Core::new(false);
        let b = LiveBoard::open(&core.url, "tok");
        until("the panes", || b.panes().len() == 3);
        (core, b)
    }

    fn tap() -> PaneInput {
        PaneInput::Tap { block: "go".into(), value: "ship".into() }
    }

    fn blocks(b: &LiveBoard, pane: usize) -> Value {
        serde_json::to_value(&b.panes()[pane].snapshot.as_option().unwrap().blocks).unwrap()
    }

    #[test]
    fn each_input_goes_up_as_swifts_does_numbered_per_pane_from_0() {
        let (core, mut b) = open();
        let mut values = serde_json::Map::new();
        values.insert("channel".into(), json!("beta"));
        values.insert("notify".into(), json!(true));
        values.insert("count".into(), Value::Null);
        let inputs = [
            tap(),
            PaneInput::Check { block: "todo".into(), item: "s".into(), done: true },
            PaneInput::Check { block: "todo".into(), item: "n".into(), done: false },
            PaneInput::Submit { block: "form".into(), values },
        ];
        let tickets: Vec<u64> = inputs.iter().map(|i| b.pane_input("pane_6", i.clone()).unwrap()).collect();
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "tap", "fields": {"block": "go", "value": "ship"}}, "pane": {"id": "pane_6"}, "seq": "0"}}));
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "check", "fields": {"block": "todo", "item": "s"}}, "pane": {"id": "pane_6"}, "seq": "1"}}));
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "uncheck", "fields": {"block": "todo", "item": "n"}}, "pane": {"id": "pane_6"}, "seq": "2"}}));
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "submit", "fields": {"block": "form", "value": {"channel": "beta", "notify": true, "count": null}}}, "pane": {"id": "pane_6"}, "seq": "3"}}));
        // another pane counts its own
        b.pane_input("pane_7", tap()).unwrap();
        assert_eq!(core.next_up()["pane"]["seq"], json!("0"));
        assert!(tickets.iter().all(|t| b.pane_answer(*t) == Some(PaneAnswer::Waiting)));
        assert_eq!(b.pane_answer(999), None, "a ticket it never gave");
    }

    #[test]
    fn a_set_takes_the_oldest_waiting_input_and_its_blocks_show() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        let second = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        core.next_up();
        let v = b.version();
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "4", "set": {"blocks": [{"name": "h", "text": {"markdown": "Release 18 · shipping"}}]}}}));
        until("the answer", || b.pane_answer(first) == Some(PaneAnswer::Taken));
        assert_eq!(b.pane_answer(second), Some(PaneAnswer::Waiting), "one answer, the oldest's");
        assert_eq!(blocks(&b, 0), json!([{"name": "h", "text": {"markdown": "Release 18 · shipping"}}]));
        assert!(b.version() > v, "the view draws again");
        // the same frame again (a replay) answers nothing
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "4", "set": {"blocks": []}}}));
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "5", "set": {"blocks": [{"name": "h", "text": {"markdown": "Out"}}]}}}));
        until("the second answer", || b.pane_answer(second) == Some(PaneAnswer::Taken));
        assert_eq!(blocks(&b, 0)[0]["text"]["markdown"], json!("Out"));
        // a set for a pane still opening opens it
        core.say(json!({"pane": {"pane": {"id": "pane_8"}, "set": {"blocks": [{"name": "x", "text": {"markdown": "Board"}}]}}}));
        until("pane_8 open", || b.panes()[2].state == pb::pane::State::STATE_OPEN);
        assert_eq!(blocks(&b, 2)[0]["name"], json!("x"), "seq 0, left out as protobuf's JSON leaves it");
    }

    #[test]
    fn an_edit_takes_it_and_asks_for_the_whole_content_whose_set_answers_nothing() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        let v = b.version();
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "1", "edit": {"edits": [{"replace": {"block": {"name": "h", "text": {"markdown": "Done"}}}}]}}}));
        until("the answer", || b.pane_answer(first) == Some(PaneAnswer::Taken));
        assert!(b.version() > v);
        assert_eq!(core.next_up(), json!({"paneCtl": {"pane": {"id": "pane_6"}, "resend": {}}}));
        // sent after the resend: the resend's set comes first, and isn't its answer
        let second = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        // the node's own edit before it had the resend: no second resend
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "2", "edit": {"edits": [{"remove": {"block": "h"}}]}}}));
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "3", "set": {"blocks": [{"name": "h", "text": {"markdown": "Done"}}]}}}));
        until("the content", || blocks(&b, 0)[0]["text"]["markdown"] == json!("Done"));
        core.nothing_up();
        assert_eq!(b.pane_answer(second), Some(PaneAnswer::Waiting));
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "4", "refused": {"input": "1", "reason": "Already out."}}}));
        until("the refusal", || b.pane_answer(second) == Some(PaneAnswer::Refused("Already out.".into())));
    }

    #[test]
    fn a_refusal_goes_to_the_oldest_waiting_input_with_its_reason() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        let second = b.pane_input("pane_6", tap()).unwrap();
        let other = b.pane_input("pane_7", tap()).unwrap();
        for _ in 0..3 {
            core.next_up();
        }
        let v = b.version();
        // core renumbered it (17): it's still this pane's oldest
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "1", "refused": {"input": "17", "reason": "Linear decides when parents close"}}}));
        until("the refusal", || b.pane_answer(first) == Some(PaneAnswer::Refused("Linear decides when parents close".into())));
        assert!(b.version() > v);
        assert_eq!((b.pane_answer(second), b.pane_answer(other)), (Some(PaneAnswer::Waiting), Some(PaneAnswer::Waiting)));
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "2", "refused": {"input": "18"}}}));
        until("the second", || b.pane_answer(second) == Some(PaneAnswer::Refused(NOT_THROUGH.into())));
        assert_eq!(b.pane_answer(other), Some(PaneAnswer::Waiting), "another pane's waits on");
        assert_eq!(blocks(&b, 0)[0]["text"]["markdown"], json!("Release 18"), "a refusal changes nothing shown");
    }

    #[test]
    fn a_pane_that_closes_refuses_what_waits_and_takes_no_more() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        let second = b.pane_input("pane_6", tap()).unwrap();
        let other = b.pane_input("pane_7", tap()).unwrap();
        for _ in 0..3 {
            core.next_up();
        }
        let v = b.version();
        // core's answer for a pane it doesn't hold
        core.close("pane_6", json!({"reason": "gone"}));
        until("the refusals", || b.pane_answer(second) == Some(PaneAnswer::Refused("This pane closed: gone.".into())));
        assert_eq!(b.pane_answer(first), Some(PaneAnswer::Refused("This pane closed: gone.".into())));
        assert_eq!(b.pane_answer(other), Some(PaneAnswer::Waiting));
        assert!(b.version() > v);
        assert_eq!(b.pane_input("pane_6", tap()), Err("This pane isn't open now.".into()));
        core.close("pane_7", json!({}));
        until("pane_7's", || b.pane_answer(other) == Some(PaneAnswer::Refused("This pane closed.".into())));
    }

    #[test]
    fn no_answer_in_time_is_refused_and_a_late_one_answers_nothing() {
        let (core, mut b) = open();
        let t = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        let v = b.version();
        std::thread::sleep(ANSWER_WITHIN / 2);
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Waiting));
        until("its time to run out", || b.pane_answer(t) == Some(PaneAnswer::Refused(NO_ANSWER.into())));
        assert!(b.version() > v, "the view draws again");
        let next = b.pane_input("pane_7", tap()).unwrap();
        core.next_up();
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "1", "set": {"blocks": [{"name": "h", "text": {"markdown": "Late"}}]}}}));
        until("the late content", || blocks(&b, 0)[0]["text"]["markdown"] == json!("Late"));
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Refused(NO_ANSWER.into())));
        assert_eq!(b.pane_answer(next), Some(PaneAnswer::Waiting), "another pane's isn't its");
        assert_eq!(ANSWER_WITHIN, Duration::from_millis(1500), "(20 s outside tests)");
    }

    #[test]
    fn with_no_stream_or_no_open_pane_it_errs_at_once() {
        let (core, mut b) = open();
        assert_eq!(b.pane_input("pane_9", tap()), Err("There's no pane pane_9 open here.".into()));
        assert_eq!(b.pane_input("pane_8", tap()), Err("This pane isn't open now.".into()), "still opening");
        core.nothing_up();

        // core turns the stream down: nothing can go
        let core = Core::new(true);
        let mut b = LiveBoard::open(&core.url, "tok");
        until("the panes", || b.panes().len() == 3);
        until("the stream refused", || b.shared.stream_gone.load(Ordering::Relaxed));
        assert_eq!(b.pane_input("pane_6", tap()), Err(NO_STREAM.into()));
    }

    #[test]
    fn new_content_reads_back_as_the_panes_snapshot() {
        let pane: pb::Pane = serde_json::from_value(panes()["panes"][2].clone()).unwrap();
        let board = json!({"items": [{"title": "Keeper", "state": "Todo", "id": "ENG-1"}], "states": ["Todo", "Done"]});
        let p = with_content(&pane, &json!({"board": board})).unwrap();
        assert_eq!(p.state, pb::pane::State::STATE_OPEN);
        let snap = serde_json::to_value(p.snapshot.as_option().unwrap()).unwrap();
        assert_eq!((snap["format"].clone(), snap["board"].clone()), (json!("PANE_FORMAT_BOARD"), board));
        assert_eq!(number(&json!("12")), Some(12));
        assert_eq!(number(&Value::Null), Some(0));
    }
}
