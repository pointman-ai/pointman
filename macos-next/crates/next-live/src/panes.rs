//! What's done in a pane's blocks, sent to its extension and answered (`Board::pane_input`, `pane_answer`), as the
//! Swift app's PaneSession and PaneBlocksView do (docs/dev/panes.md, "Frames"). Each input goes up the stream as a
//! `pane` frame with that pane's next `seq`, one at a time per pane and block. The node's answer comes back through
//! core: the pane's content anew (a `set`, or an `edit`, applied here as PaneEdits.swift applies it; one that can't
//! apply asks for the whole content with `resend`), `refused` and why, or `paneCtl closed` when the pane is gone.
//! An input is taken once its own block's content moves, as a checklist's ticks hold in Swift until its items change:
//! content the node sends on its own that leaves that block as it was settles nothing. Core numbers inputs again on
//! their way to the node, so a refusal goes to the pane's oldest waiting input, and the node answers in order. No
//! answer in time: the input lapses.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use next_board::page_pane::{FILE_GONE, Messages};
use next_board::{PageFile, PaneAnswer, PaneInput, WAITS, pane_closed, pb};
use serde_json::{Value, json};

use crate::{Shared, Want, pane_edits};

/// How long an input waits for its machine's answer.
pub(crate) const ANSWER_WITHIN: Duration = Duration::from_secs(20);

const NO_STREAM: &str = "Not connected to the board's stream, so it can't go.";
/// Swift's words for a refusal with no reason
const NOT_THROUGH: &str = "That didn't go through.";

/// An input sent, still waiting for what comes of it.
struct Waiting {
    ticket: u64,
    /// the block it's on, by name
    block: String,
    /// that block as it was when the input went (None: the pane's content had no such block)
    before: Option<Value>,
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
    /// each pane's inputs still waiting, oldest first: one per block
    waiting: HashMap<String, Vec<Waiting>>,
    /// the panes asked to `resend` whose whole content hasn't come yet
    resending: HashSet<String>,
    /// how long its inputs wait, if not `ANSWER_WITHIN`: only the test of lapsing shortens it
    within: Option<Duration>,
}

/// How long a page's file may take to come, all its parts (Swift's PaneSession.get).
pub(crate) const FILE_WITHIN: Duration = Duration::from_secs(30);

/// Page panes' files asked for from here and their node's messages (EXT-220, next_board::page_pane).
#[derive(Default)]
pub(crate) struct Pages {
    /// the last `req` given
    last: u64,
    /// each page pane's first file, as its node's `opened` said
    paths: HashMap<String, String>,
    /// the files still coming, by `req`: the pane, the parts so far, and when it was asked for
    coming: HashMap<u64, (String, PageFile, std::time::Instant)>,
    /// files come, or that won't, until they're taken
    done: HashMap<u64, Result<PageFile, String>>,
    /// each page pane's messages from its node, until its page takes them
    messages: HashMap<String, Messages>,
}

/// Asks `pane`'s node for its file at `path`, if the stream is there and the pane is listed open or opening: the
/// `req` its parts come back with.
pub(crate) fn page_get(shared: &Shared, pane: &str, path: &str) -> Result<u64, String> {
    if shared.stream_gone.load(Ordering::Relaxed) {
        return Err(NO_STREAM.into());
    }
    match shared.state.lock().unwrap().panes.iter().find(|p| p.id.as_deref() == Some(pane)) {
        None => return Err(format!("There's no pane {pane} open here.")),
        Some(p) if p.state != pb::pane::State::STATE_OPEN && p.state != pb::pane::State::STATE_OPENING => {
            return Err("This pane isn't open now.".into());
        }
        Some(_) => {}
    }
    let mut pages = shared.pages.lock().unwrap();
    pages.last += 1;
    let req = pages.last;
    if !shared.up.send(&json!({"paneCtl": {"pane": {"id": pane}, "get": {"path": path, "req": req.to_string()}}})) {
        return Err(NO_STREAM.into());
    }
    let file = PageFile { status: 200, content_type: "application/octet-stream".into(), data: vec![] };
    pages.coming.insert(req, (pane.to_string(), file, std::time::Instant::now()));
    Ok(req)
}

/// What came of `req`, given once: None while its parts are coming and its time isn't up.
pub(crate) fn page_file(shared: &Shared, req: u64) -> Option<Result<PageFile, String>> {
    let mut pages = shared.pages.lock().unwrap();
    if pages.coming.get(&req).is_some_and(|(_, _, since)| since.elapsed() >= FILE_WITHIN) {
        pages.coming.remove(&req);
        return Some(Err(FILE_GONE.into()));
    }
    pages.done.remove(&req)
}

pub(crate) fn page_messages(shared: &Shared, pane: &str) -> Vec<Value> {
    shared.pages.lock().unwrap().messages.get_mut(pane).map(Messages::take).unwrap_or_default()
}

pub(crate) fn page_path(shared: &Shared, pane: &str) -> Option<String> {
    shared.pages.lock().unwrap().paths.get(pane).cloned()
}

/// One part of a file asked for from here (`pane file`): kept until the last, in order, then done.
fn page_part(shared: &Shared, f: &Value) {
    let Some(req) = number(&f["req"]) else { return };
    let mut pages = shared.pages.lock().unwrap();
    let Some((_, file, _)) = pages.coming.get_mut(&req) else { return };
    if let Some(d) = f["data"].as_str().and_then(|d| B64.decode(d).ok()) {
        file.data.extend(d);
    }
    if let Some(s) = f["status"].as_u64().and_then(|s| u16::try_from(s).ok()) {
        file.status = s;
    }
    if let Some(t) = f["contentType"].as_str() {
        file.content_type = t.to_string();
    }
    if f["more"].as_bool() != Some(true) {
        let (_, file, _) = pages.coming.remove(&req).expect("coming");
        pages.done.insert(req, Ok(file));
    }
}

/// A page pane's node closed it: its files won't come, and its messages go.
fn page_closed(shared: &Shared, pane: &str) {
    let mut pages = shared.pages.lock().unwrap();
    let gone: Vec<u64> = pages.coming.iter().filter(|(_, (p, _, _))| p == pane).map(|(r, _)| *r).collect();
    for req in gone {
        pages.coming.remove(&req);
        pages.done.insert(req, Err(FILE_GONE.into()));
    }
    pages.messages.remove(pane);
}

/// A stream frame's whole number: a string in protobuf's JSON, 0 left out.
fn number(v: &Value) -> Option<u64> {
    match v {
        Value::Null => Some(0),
        Value::String(s) => s.parse().ok(),
        other => other.as_u64(),
    }
}

/// Sends `input` up the stream for `pane`, if the stream is there, the pane is listed open, and nothing sent from
/// that block of it still waits; the ticket to ask by.
pub(crate) fn send(shared: &Arc<Shared>, pane: &str, input: PaneInput) -> Result<u64, String> {
    if shared.stream_gone.load(Ordering::Relaxed) {
        return Err(NO_STREAM.into());
    }
    // (inputs, then the panes, as a frame heard takes them: what's waiting and what its block was agree)
    let mut guard = shared.inputs.lock().unwrap();
    let ins = &mut *guard;
    let before = match shared.state.lock().unwrap().panes.iter().find(|p| p.id.as_deref() == Some(pane)) {
        None => return Err(format!("There's no pane {pane} open here.")),
        Some(p) if p.state != pb::pane::State::STATE_OPEN => return Err("This pane isn't open now.".into()),
        Some(p) => block_in(&blocks_of(p), input.block()).cloned(),
    };
    if ins.waiting.get(pane).is_some_and(|w| w.iter().any(|w| w.block == input.block())) {
        return Err(WAITS.into());
    }
    let seq = ins.seq.get(pane).copied().unwrap_or(0);
    // (sent while held, so the seqs and what waits go in the order they went)
    if !shared.up.send(&json!({"pane": {"input": input.typed(), "pane": {"id": pane}, "seq": seq.to_string()}})) {
        return Err(NO_STREAM.into());
    }
    ins.seq.insert(pane.to_string(), seq + 1);
    ins.last += 1;
    let ticket = ins.last;
    ins.answers.insert(ticket, PaneAnswer::Waiting);
    ins.waiting.entry(pane.to_string()).or_default().push(Waiting { ticket, block: input.block().to_string(), before });
    let within = ins.within.unwrap_or(ANSWER_WITHIN);
    drop(guard);
    let (weak, pane) = (Arc::downgrade(shared), pane.to_string());
    let _ = std::thread::Builder::new().name("live-pane-wait".into()).spawn(move || {
        std::thread::sleep(within);
        if let Some(shared) = weak.upgrade() {
            lapse(&shared, &pane, ticket);
        }
    });
    Ok(ticket)
}

/// An input nothing answers (a controlled Mac's pointer and keys: pane_control.rs), as the pane's next `seq`, so the
/// pane's inputs stay in the order they went. A screen pane has no blocks, so no input of its waits for its answer.
pub(crate) fn send_unanswered(shared: &Arc<Shared>, pane: &str, input: Value) -> Result<(), String> {
    if shared.stream_gone.load(Ordering::Relaxed) {
        return Err(NO_STREAM.into());
    }
    let mut ins = shared.inputs.lock().unwrap();
    let seq = ins.seq.get(pane).copied().unwrap_or(0);
    if !shared.up.send(&json!({"pane": {"input": input, "pane": {"id": pane}, "seq": seq.to_string()}})) {
        return Err(NO_STREAM.into());
    }
    ins.seq.insert(pane.to_string(), seq + 1);
    Ok(())
}

pub(crate) fn answer(shared: &Shared, ticket: u64) -> Option<PaneAnswer> {
    shared.inputs.lock().unwrap().answers.get(&ticket).cloned()
}

/// Still waiting when its time is up: lapsed, and its block takes another.
fn lapse(shared: &Shared, pane: &str, ticket: u64) {
    let mut guard = shared.inputs.lock().unwrap();
    let ins = &mut *guard;
    let Some(waiting) = ins.waiting.get_mut(pane) else { return };
    let Some(i) = waiting.iter().position(|w| w.ticket == ticket) else { return };
    waiting.remove(i);
    ins.answers.insert(ticket, PaneAnswer::Lapsed);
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
    if let Some(set) = f.get("set") {
        ins.resending.remove(id);
        if let Some(blocks) = show(shared, id, |p| with_content(p, set).ok_or_else(|| "its new content doesn't read as blocks or a board".into())) {
            settle(ins, id, &blocks);
        }
    } else if let Some(edit) = f.get("edit") {
        match show(shared, id, |p| edited(p, &edit["edits"])) {
            Some(blocks) => settle(ins, id, &blocks),
            // all or none: nothing shows of one that can't apply, and the whole content comes again (Swift's), once
            None => {
                if ins.resending.insert(id.to_string()) && !shared.up.send(&json!({"paneCtl": {"pane": {"id": id}, "resend": {}}})) {
                    ins.resending.remove(id);
                }
                return;
            }
        }
    } else if let Some(r) = f.get("refused") {
        let why = r["reason"].as_str().filter(|s| !s.is_empty()).unwrap_or(NOT_THROUGH);
        if let Some(w) = ins.waiting.get_mut(id).filter(|w| !w.is_empty()).map(|w| w.remove(0)) {
            ins.answers.insert(w.ticket, PaneAnswer::Refused(why.into()));
        }
    } else if let Some(file) = f.get("file") {
        drop(guard);
        page_part(shared, file);
        return;
    } else if let Some(m) = f.get("message") {
        drop(guard);
        shared.pages.lock().unwrap().messages.entry(id.to_string()).or_default().push(m["data"].clone());
    } else {
        return; // an input (not ours to hear)
    }
    shared.changed();
}

/// Each input waiting on pane `id` whose block isn't as it was when the input went: taken.
fn settle(ins: &mut Inputs, id: &str, blocks: &Value) {
    let Inputs { waiting, answers, .. } = ins;
    let Some(waiting) = waiting.get_mut(id) else { return };
    waiting.retain(|w| {
        let moved = block_in(blocks, &w.block) != w.before.as_ref();
        if moved {
            answers.insert(w.ticket, PaneAnswer::Taken);
        }
        !moved
    });
}

/// The block named `name` in a pane's blocks, inside stacks and tabs too, as PaneEdits finds one (names are unique in
/// a pane).
fn block_in<'a>(blocks: &'a Value, name: &str) -> Option<&'a Value> {
    for b in blocks.as_array()? {
        if b["name"].as_str() == Some(name) {
            return Some(b);
        }
        let layout = &b["layout"];
        let tabs = layout["tabs"]["tabs"].as_array().into_iter().flatten().map(|t| &t["children"]);
        if let Some(found) = std::iter::once(&layout["stack"]["children"]).chain(tabs).find_map(|c| block_in(c, name)) {
            return Some(found);
        }
    }
    None
}

/// A pane's blocks as its snapshot holds them now, as JSON.
fn blocks_of(pane: &pb::Pane) -> Value {
    pane.snapshot.as_option().and_then(|s| serde_json::to_value(&s.blocks).ok()).unwrap_or_default()
}

fn ctl_frame(shared: &Shared, f: &Value) {
    let Some(id) = f["pane"]["id"].as_str() else { return };
    // a video pane opened here: where its node is, and when it closes (video.rs)
    crate::video::ctl(shared, id, f);
    // this device's call pane: its feed made from the node's `opened`, its `direct` and `closed` (calls.rs)
    crate::calls::ctl(shared, id, f);
    // a screen pane's control from here: the grant its node holds now, or none and why (pane_control.rs)
    crate::pane_control::ctl(shared, id, f);
    if f.get("controlled").is_some() {
        shared.changed();
        return;
    }
    if let Some(closed) = f.get("closed") {
        let code = closed["reason"].as_str();
        let why = pane_closed(code);
        let mut guard = shared.inputs.lock().unwrap();
        let ins = &mut *guard;
        for w in ins.waiting.remove(id).unwrap_or_default() {
            ins.answers.insert(w.ticket, PaneAnswer::Refused(why.clone()));
        }
        ins.resending.remove(id);
        drop(guard);
        page_closed(shared, id);
        // its node gone: away, to be claimed again (Swift's); else closed. Core's list says which, again.
        let now = if code == Some("node_gone") { pb::pane::State::STATE_AWAY } else { pb::pane::State::STATE_CLOSED };
        set_state(shared, id, now, code);
        shared.want(Want::Lists);
    } else if let Some(opened) = f.get("opened") {
        if let Some(path) = opened["path"].as_str() {
            shared.pages.lock().unwrap().paths.insert(id.to_string(), path.to_string());
        }
        set_state(shared, id, pb::pane::State::STATE_OPEN, None);
    } else {
        return;
    }
    shared.changed();
}

/// The pane's state now, and the code it closed with (None while it's open).
fn set_state(shared: &Shared, id: &str, now: pb::pane::State, closed: Option<&str>) {
    if let Some(p) = shared.state.lock().unwrap().panes.iter_mut().find(|p| p.id.as_deref() == Some(id)) {
        p.state = now.into();
        p.close_reason = closed.map(String::from);
    }
}

/// The pane's content as `new` makes it: its snapshot holds it now, and its blocks now come back. None, and nothing
/// changed, for a pane not listed or content that can't be made.
fn show(shared: &Shared, id: &str, new: impl FnOnce(&pb::Pane) -> Result<pb::Pane, String>) -> Option<Value> {
    let mut st = shared.state.lock().unwrap();
    let pane = st.panes.iter_mut().find(|p| p.id.as_deref() == Some(id))?;
    match new(pane) {
        Ok(p) => {
            *pane = p;
            Some(blocks_of(pane))
        }
        Err(why) => {
            eprintln!("pointman-next: pane {id}: {why}");
            None
        }
    }
}

/// `pane` with its content edited by `edits` (PaneEdit, as the frame has them): all or none, why when one can't apply.
fn edited(pane: &pb::Pane, edits: &Value) -> Result<pb::Pane, String> {
    let snap = serde_json::to_value(pane.snapshot.as_option().ok_or("no content yet to edit")?).map_err(|e| e.to_string())?;
    let mut content = json!({});
    for k in ["blocks", "board"] {
        if let Some(v) = snap.get(k).filter(|v| !v.is_null()) {
            content[k] = v.clone();
        }
    }
    let content: pb::PaneContent = serde_json::from_value(content).map_err(|e| format!("its content doesn't read: {e}"))?;
    let edits: Vec<pb::PaneEdit> = serde_json::from_value(edits.clone()).map_err(|e| format!("its edit doesn't read: {e}"))?;
    let after = pane_edits::apply(&content, &edits)?;
    let after = serde_json::to_value(&after).map_err(|e| e.to_string())?;
    with_content(pane, &after).ok_or_else(|| "its edited content doesn't read as blocks or a board".into())
}

/// `pane` with `set` (PaneContent: `blocks`, or a `board`) as its snapshot's content.
fn with_content(pane: &pb::Pane, set: &Value) -> Option<pb::Pane> {
    let mut p = serde_json::to_value(pane).ok()?;
    let snap = &mut p["snapshot"];
    if let Some(o) = snap.as_object_mut() {
        o.remove("blocks");
        o.remove("board");
    }
    let format = match set.get("board").filter(|b| !b.is_null()) {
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

    /// Release 18's blocks: a heading; a button (go); two checklists (todo, chores); a form; a stack holding a button
    /// (inner); tabs holding a checklist (deep).
    fn content() -> Value {
        json!([
            {"name": "h", "text": {"markdown": "Release 18"}},
            {"name": "go", "input": {"actions": {"buttons": [{"id": "ship", "title": "Ship"}]}}},
            {"name": "todo", "input": {"checklist": {"items": [{"id": "n", "text": "Release notes", "done": true}, {"id": "s", "text": "Screenshots"}]}}},
            {"name": "chores", "input": {"checklist": {"items": [{"id": "d", "text": "Dishes"}]}}},
            {"name": "form", "input": {"form": {"fields": [{"id": "note", "kind": "KIND_TEXT", "label": "Note"}]}}},
            {"name": "s", "layout": {"stack": {"children": [{"name": "inner", "input": {"actions": {"buttons": [{"id": "a", "title": "A"}]}}}]}}},
            {"name": "t", "layout": {"tabs": {"tabs": [{"id": "x", "title": "X", "children": [
                {"name": "deep", "input": {"checklist": {"items": [{"id": "z", "text": "Zip"}]}}}]}]}}}
        ])
    }

    /// `content()` with what's at `at` (a JSON pointer) now `v`
    fn with(at: &str, v: Value) -> Value {
        let mut c = content();
        *c.pointer_mut(at).unwrap_or_else(|| panic!("{at} in the content")) = v;
        c
    }

    /// Release 18's pane, open (pane_6); Linear's, open (pane_7); one still opening (pane_8).
    fn panes() -> Value {
        json!({"panes": [
            {"id": "pane_6", "open": "release", "state": "STATE_OPEN", "format": "PANE_FORMAT_BLOCKS", "title": "Release 18",
             "snapshot": {"format": "PANE_FORMAT_BLOCKS", "blocks": content()}},
            {"id": "pane_7", "open": "board", "state": "STATE_OPEN", "title": "Linear"},
            {"id": "pane_8", "open": "board", "state": "STATE_OPENING"}]})
    }

    /// pane_6's content anew
    fn set(seq: u64, blocks: Value) -> Value {
        json!({"pane": {"pane": {"id": "pane_6"}, "seq": seq.to_string(), "set": {"blocks": blocks}}})
    }

    /// pane_6's content edited
    fn edit(seq: u64, edits: Value) -> Value {
        json!({"pane": {"pane": {"id": "pane_6"}, "seq": seq.to_string(), "edit": {"edits": edits}}})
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

        /// core closes `pane`: listed so from now on (away when its node went), and its apps told why
        fn close(&self, pane: &str, closed: Value) {
            let now = if closed["reason"] == json!("node_gone") { "STATE_AWAY" } else { "STATE_CLOSED" };
            for p in self.listed.lock().unwrap()["panes"].as_array_mut().unwrap() {
                if p["id"] == json!(pane) {
                    p["state"] = json!(now);
                    p["closeReason"] = closed["reason"].clone();
                }
            }
            self.say(json!({"paneCtl": {"pane": {"id": pane}, "closed": closed}}));
        }

        /// `pane` opens on its node: listed open from now on (a list loaded meanwhile agrees), and its apps told
        fn opened(&self, pane: &str) {
            for p in self.listed.lock().unwrap()["panes"].as_array_mut().unwrap() {
                if p["id"] == json!(pane) {
                    p["state"] = json!("STATE_OPEN");
                }
            }
            self.say(json!({"paneCtl": {"pane": {"id": pane}, "opened": {}}}));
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

    fn tick(block: &str, item: &str) -> PaneInput {
        PaneInput::Check { block: block.into(), item: item.into(), done: true }
    }

    fn blocks(b: &LiveBoard, pane: usize) -> Value {
        serde_json::to_value(&b.panes()[pane].snapshot.as_option().unwrap().blocks).unwrap()
    }

    /// the heading pane_6 shows
    fn heading(b: &LiveBoard) -> Value {
        blocks(b, 0)[0]["text"]["markdown"].clone()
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
            tick("todo", "s"),
            PaneInput::Check { block: "chores".into(), item: "d".into(), done: false },
            PaneInput::Submit { block: "form".into(), values },
        ];
        let tickets: Vec<u64> = inputs.iter().map(|i| b.pane_input("pane_6", i.clone()).unwrap()).collect();
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "tap", "fields": {"block": "go", "value": "ship"}}, "pane": {"id": "pane_6"}, "seq": "0"}}));
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "check", "fields": {"block": "todo", "item": "s"}}, "pane": {"id": "pane_6"}, "seq": "1"}}));
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "uncheck", "fields": {"block": "chores", "item": "d"}}, "pane": {"id": "pane_6"}, "seq": "2"}}));
        assert_eq!(core.next_up(), json!({"pane": {"input": {"kind": "submit", "fields": {"block": "form", "value": {"channel": "beta", "notify": true, "count": null}}}, "pane": {"id": "pane_6"}, "seq": "3"}}));
        // another pane counts its own
        b.pane_input("pane_7", tap()).unwrap();
        assert_eq!(core.next_up()["pane"]["seq"], json!("0"));
        assert!(tickets.iter().all(|t| b.pane_answer(*t) == Some(PaneAnswer::Waiting)));
        assert_eq!(b.pane_answer(999), None, "a ticket it never gave");
    }

    #[test]
    fn one_input_waits_per_pane_and_block() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        assert_eq!(b.pane_input("pane_6", tap()), Err(WAITS.into()), "its block still waits");
        assert_eq!(b.pane_input("pane_6", PaneInput::Tap { block: "go".into(), value: "hold".into() }), Err(WAITS.into()), "another button of it too");
        core.nothing_up();
        // another block of the pane goes, and so does the same block of another pane
        let todo = b.pane_input("pane_6", tick("todo", "s")).unwrap();
        assert_eq!(core.next_up()["pane"]["seq"], json!("1"), "the one refused here took no seq");
        b.pane_input("pane_7", tap()).unwrap();
        core.next_up();
        assert_eq!(b.pane_input("pane_6", tick("todo", "n")), Err(WAITS.into()));
        // once answered, the block takes another
        core.say(set(1, with("/1/input/actions/buttons/0/title", json!("Shipping"))));
        until("the answer", || b.pane_answer(first) == Some(PaneAnswer::Taken));
        let again = b.pane_input("pane_6", tap()).unwrap();
        assert_eq!(core.next_up()["pane"]["seq"], json!("2"));
        core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": "2", "refused": {"reason": "Not yet."}}}));
        until("the refusal", || b.pane_answer(todo) == Some(PaneAnswer::Refused("Not yet.".into())));
        assert!(b.pane_input("pane_6", tick("todo", "s")).is_ok(), "refused, it takes another");
        assert_eq!(b.pane_answer(again), Some(PaneAnswer::Waiting));
    }

    #[test]
    fn a_set_settles_only_the_inputs_whose_own_block_moved() {
        let (core, mut b) = open();
        let go = b.pane_input("pane_6", tap()).unwrap();
        let todo = b.pane_input("pane_6", tick("todo", "s")).unwrap();
        let inner = b.pane_input("pane_6", PaneInput::Tap { block: "inner".into(), value: "a".into() }).unwrap();
        let deep = b.pane_input("pane_6", tick("deep", "z")).unwrap();
        for _ in 0..4 {
            core.next_up();
        }
        let waiting = |b: &LiveBoard, t: u64| b.pane_answer(t) == Some(PaneAnswer::Waiting);
        // the node's own set, which leaves each of those blocks as it was: shown, and nothing settled
        let v = b.version();
        core.say(set(4, with("/0/text/markdown", json!("Release 18 · shipping"))));
        until("the content", || heading(&b) == json!("Release 18 · shipping"));
        assert!(b.version() > v, "the view draws again");
        assert!([go, todo, inner, deep].iter().all(|&t| waiting(&b, t)), "the node's own change answers none");
        // a set that ticks todo's row takes todo's input only
        core.say(set(5, with("/2/input/checklist/items/1", json!({"id": "s", "text": "Screenshots", "done": true}))));
        until("todo's", || b.pane_answer(todo) == Some(PaneAnswer::Taken));
        assert!([go, inner, deep].iter().all(|&t| waiting(&b, t)));
        assert_eq!(heading(&b), json!("Release 18"), "the whole content, as it came");
        // a block inside a stack, and inside a tab, is found by its name
        let mut c = with("/5/layout/stack/children/0/input/actions/buttons/0/title", json!("A again"));
        c[2]["input"]["checklist"]["items"][1]["done"] = json!(true);
        core.say(set(6, c.clone()));
        until("inner's", || b.pane_answer(inner) == Some(PaneAnswer::Taken));
        assert!(waiting(&b, go) && waiting(&b, deep));
        c[6]["layout"]["tabs"]["tabs"][0]["children"][0]["input"]["checklist"]["items"][0]["done"] = json!(true);
        core.say(set(7, c.clone()));
        until("deep's", || b.pane_answer(deep) == Some(PaneAnswer::Taken));
        // the same frame again (a replay) answers nothing, though it would have
        let gone = json!([c[0].clone()]);
        core.say(set(7, gone.clone()));
        c[0]["text"]["markdown"] = json!("Release 18 · 8");
        core.say(set(8, c.clone()));
        until("the next content", || heading(&b) == json!("Release 18 · 8"));
        assert!(waiting(&b, go));
        // its block gone from the content is its block moved
        core.say(set(9, gone));
        until("go's", || b.pane_answer(go) == Some(PaneAnswer::Taken));
        // a set for a pane still opening opens it
        core.say(json!({"pane": {"pane": {"id": "pane_8"}, "set": {"blocks": [{"name": "x", "text": {"markdown": "Board"}}]}}}));
        until("pane_8 open", || b.panes()[2].state == pb::pane::State::STATE_OPEN);
        assert_eq!(blocks(&b, 2)[0]["name"], json!("x"), "seq 0, left out as protobuf's JSON leaves it");
    }

    #[test]
    fn an_edit_is_applied_and_settles_only_the_inputs_whose_own_block_moved() {
        let (core, mut b) = open();
        let go = b.pane_input("pane_6", tap()).unwrap();
        let todo = b.pane_input("pane_6", tick("todo", "s")).unwrap();
        let deep = b.pane_input("pane_6", tick("deep", "z")).unwrap();
        for _ in 0..3 {
            core.next_up();
        }
        // the node's own edit, of another block: applied, nothing settled, and nothing asked for again
        let v = b.version();
        core.say(edit(1, json!([{"replace": {"block": {"name": "h", "text": {"markdown": "Release 18 · edited"}}}}])));
        until("the edit", || heading(&b) == json!("Release 18 · edited"));
        assert!(b.version() > v, "the view draws again");
        assert_eq!([b.pane_answer(go), b.pane_answer(todo), b.pane_answer(deep)], [Some(PaneAnswer::Waiting), Some(PaneAnswer::Waiting), Some(PaneAnswer::Waiting)]);
        core.nothing_up();
        // an edit that moves todo takes todo's; one that moves a block inside tabs takes deep's
        core.say(edit(2, json!([{"replace": {"block": {"name": "todo", "input": {"checklist": {"items": [{"id": "n", "text": "Release notes", "done": true}, {"id": "s", "text": "Screenshots", "done": true}]}}}}}])));
        until("todo's", || b.pane_answer(todo) == Some(PaneAnswer::Taken));
        core.say(edit(3, json!([{"replace": {"block": {"name": "deep", "input": {"checklist": {"items": [{"id": "z", "text": "Zip", "done": true}]}}}}}])));
        until("deep's", || b.pane_answer(deep) == Some(PaneAnswer::Taken));
        assert_eq!(b.pane_answer(go), Some(PaneAnswer::Waiting));
        // one that can't apply (no block "nope"): nothing of it shows, and the whole content's asked for, once
        core.say(edit(4, json!([{"replace": {"block": {"name": "go", "text": {"markdown": "gone"}}}}, {"remove": "nope"}])));
        assert_eq!(core.next_up(), json!({"paneCtl": {"pane": {"id": "pane_6"}, "resend": {}}}));
        core.say(edit(5, json!([{"remove": "nope"}])));
        core.nothing_up();
        assert_eq!(b.pane_answer(go), Some(PaneAnswer::Waiting), "all or none: go wasn't replaced");
        assert_eq!(blocks(&b, 0)[1]["name"], json!("go"));
        // the resend's set follows the same rule: go as it was settles nothing
        let mut now = blocks(&b, 0);
        now[0]["text"]["markdown"] = json!("Release 18 · whole");
        core.say(set(6, now.clone()));
        until("the whole content", || heading(&b) == json!("Release 18 · whole"));
        assert_eq!(b.pane_answer(go), Some(PaneAnswer::Waiting));
        // it came, so the next edit that can't apply asks again; a set that moves go takes it
        core.say(edit(7, json!([{"remove": "nope"}])));
        assert_eq!(core.next_up(), json!({"paneCtl": {"pane": {"id": "pane_6"}, "resend": {}}}));
        now[1]["input"]["actions"]["buttons"][0]["title"] = json!("Shipped");
        core.say(set(8, now));
        until("go's", || b.pane_answer(go) == Some(PaneAnswer::Taken));
    }

    #[test]
    fn a_refusal_goes_to_the_oldest_waiting_input_with_its_reason() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        let second = b.pane_input("pane_6", tick("todo", "s")).unwrap();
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
        assert_eq!(heading(&b), json!("Release 18"), "a refusal changes nothing shown");
    }

    #[test]
    fn a_pane_that_closes_refuses_what_waits_in_swifts_words() {
        let (core, mut b) = open();
        let first = b.pane_input("pane_6", tap()).unwrap();
        let second = b.pane_input("pane_6", tick("todo", "s")).unwrap();
        let other = b.pane_input("pane_7", tap()).unwrap();
        for _ in 0..3 {
            core.next_up();
        }
        let v = b.version();
        // core's answer for a pane it doesn't hold
        core.close("pane_6", json!({"reason": "gone"}));
        let away = "It closed while this app was away.";
        until("the refusals", || b.pane_answer(second) == Some(PaneAnswer::Refused(away.into())));
        assert_eq!(b.pane_answer(first), Some(PaneAnswer::Refused(away.into())));
        assert_eq!(b.pane_answer(other), Some(PaneAnswer::Waiting));
        assert!(b.version() > v);
        assert_eq!((b.panes()[0].state, b.panes()[0].close_reason.as_deref()), (pb::pane::State::STATE_CLOSED.into(), Some("gone")), "the code kept, for the view's words");
        assert_eq!(b.pane_input("pane_6", tap()), Err("This pane isn't open now.".into()));
        // no reason, and a sentence of the node's own
        core.close("pane_7", json!({}));
        until("pane_7's", || b.pane_answer(other) == Some(PaneAnswer::Refused("It closed.".into())));
        core.opened("pane_8");
        until("pane_8 open", || b.panes()[2].state == pb::pane::State::STATE_OPEN);
        let t = b.pane_input("pane_8", tap()).unwrap();
        core.next_up();
        core.close("pane_8", json!({"reason": "the extension stopped"}));
        until("pane_8's", || b.pane_answer(t) == Some(PaneAnswer::Refused("The extension stopped.".into())));
    }

    /// EXT-220: a page pane's file is asked for with a `req` of this app's, its parts (base64) joined in order once the
    /// last comes, given once; its node's messages wait in order until taken; `opened` names its first file; a close
    /// fails what's still coming and drops what waits. A page's input goes up unanswered, so the next goes at once.
    #[test]
    fn a_page_panes_files_join_its_messages_wait_and_its_inputs_go_unanswered() {
        let (core, mut b) = open();
        let f = |seq: u64, file: Value| json!({"pane": {"pane": {"id": "pane_6"}, "seq": seq.to_string(), "file": file}});
        let req = b.page_get("pane_6", "index.html").unwrap();
        assert_eq!(core.next_up(), json!({"paneCtl": {"pane": {"id": "pane_6"}, "get": {"path": "index.html", "req": req.to_string()}}}));
        core.say(f(0, json!({"req": req.to_string(), "path": "index.html", "status": 200, "contentType": "text/html; charset=utf-8",
                             "data": B64.encode("<h1>Dr"), "more": true})));
        core.say(f(1, json!({"req": req.to_string(), "path": "index.html", "status": 200, "contentType": "text/html; charset=utf-8",
                             "data": B64.encode("aw</h1>"), "part": "1"})));
        let mut got = None;
        until("the file", || {
            got = b.page_file(req);
            got.is_some()
        });
        let want = PageFile { status: 200, content_type: "text/html; charset=utf-8".into(), data: b"<h1>Draw</h1>".to_vec() };
        assert_eq!(got, Some(Ok(want)));
        assert_eq!(b.page_file(req), None, "given once");
        // a 404, in one part with no data
        let missing = b.page_get("pane_6", "nope.js").unwrap();
        core.next_up();
        core.say(f(2, json!({"req": missing.to_string(), "path": "nope.js", "status": 404, "contentType": "text/plain; charset=utf-8"})));
        until("the 404", || matches!(b.page_file(missing), Some(Ok(PageFile { status: 404, .. }))));
        // the node's messages, in order
        for (i, n) in [3, 4].into_iter().enumerate() {
            core.say(json!({"pane": {"pane": {"id": "pane_6"}, "seq": n.to_string(), "message": {"data": {"type": "add", "n": i}}}}));
        }
        let mut m = vec![];
        until("the messages", || {
            m.extend(b.page_messages("pane_6"));
            m.len() == 2
        });
        assert_eq!(m, vec![json!({"type": "add", "n": 0}), json!({"type": "add", "n": 1})]);
        assert!(b.page_messages("pane_6").is_empty(), "taken");
        // inputs: two from one block, neither waiting on the other
        let tap = json!({"kind": "tap", "fields": {"block": "change", "value": [1]}});
        b.page_input("pane_6", tap.clone()).unwrap();
        b.page_input("pane_6", tap.clone()).unwrap();
        assert_eq!(core.next_up(), json!({"pane": {"input": tap, "pane": {"id": "pane_6"}, "seq": "0"}}));
        assert_eq!(core.next_up()["pane"]["seq"], json!("1"));
        // opened names its first file; a close fails what's coming
        assert_eq!(b.page_path("pane_8"), None);
        core.say(json!({"paneCtl": {"pane": {"id": "pane_8"}, "opened": {"format": "PANE_FORMAT_PAGE", "path": "app/index.html"}}}));
        until("its path", || b.page_path("pane_8").as_deref() == Some("app/index.html"));
        let coming = b.page_get("pane_6", "big.js").unwrap();
        core.next_up();
        core.close("pane_6", json!({"reason": "gone"}));
        until("the close", || b.page_file(coming).is_some());
        assert_eq!(b.page_get("pane_6", "index.html"), Err("This pane isn't open now.".into()));
    }

    /// dd-panes (VEL-103): a screen pane's control from here (pane_control.rs). Nothing goes before the node says it
    /// holds a grant; then each input goes up as the pane's next frame, unanswered; the node's word with no `until`
    /// turns it off and says why; given back, it's off at once; a close ends it. With no device key, on is refused.
    #[test]
    fn a_screen_panes_inputs_go_only_while_its_node_holds_a_grant() {
        let core = Core::new(false);
        core.listed.lock().unwrap()["panes"].as_array_mut().unwrap().push(json!({"id": "pane_9", "extension": {"id": "screen"},
            "open": "live", "state": "STATE_OPEN", "format": "PANE_FORMAT_VIDEO", "machine": {"id": "machine_1", "name": "mac-m4"}}));
        let mut b = LiveBoard::open(&core.url, "tok");
        until("the panes", || b.panes().len() == 4);
        let key = |down| next_board::RemoteEvent::Key { code: 0x0F, chars: "r".into(), mods: vec!["cmd"], down };
        assert_eq!(b.pane_remote("pane_9", key(true)), Err("control is off".into()));
        core.nothing_up();

        let until_at = next_board::controlled::rfc3339(next_board::unix_now() + 3600);
        core.say(json!({"paneCtl": {"pane": {"id": "pane_9"}, "controlled": {"until": until_at,
            "by": {"person": {"name": "james"}, "device": {"name": "James's iPad"}}}}}));
        until("the grant", || b.pane_control("pane_9").on(next_board::unix_now()));
        let click = next_board::RemoteEvent::Pointer { x: 0.25, y: 0.75, phase: next_board::pane_control::Phase::Down,
            button: next_board::pane_control::Button::Left, clicks: 1, mods: vec![] };
        b.pane_remote("pane_9", click).unwrap();
        b.pane_remote("pane_9", key(true)).unwrap();
        assert_eq!(core.next_up(), json!({"pane": {"pane": {"id": "pane_9"}, "seq": "0", "input": {"kind": "pointer",
            "fields": {"x": 0.25, "y": 0.75, "phase": "down", "button": "left", "clicks": 1}}}}));
        assert_eq!(core.next_up(), json!({"pane": {"pane": {"id": "pane_9"}, "seq": "1", "input": {"kind": "key",
            "fields": {"code": 15, "chars": "r", "mods": ["cmd"], "phase": "down"}}}}));
        assert_eq!(b.pane_answer(1), None, "nothing waits on them");

        core.say(json!({"paneCtl": {"pane": {"id": "pane_9"}, "controlled": {"reason": "Allow pointman-node in Accessibility"}}}));
        until("off, and why", || !b.pane_control("pane_9").on(next_board::unix_now()));
        assert_eq!(b.pane_control("pane_9").problem(next_board::unix_now()).as_deref(), Some("Allow pointman-node in Accessibility"));
        assert_eq!(b.pane_remote("pane_9", key(false)), Err("control is off".into()));

        core.say(json!({"paneCtl": {"pane": {"id": "pane_9"}, "controlled": {"until": until_at}}}));
        until("on again", || b.pane_control("pane_9").on(next_board::unix_now()));
        b.set_pane_control("pane_9", false).unwrap();
        assert!(!b.pane_control("pane_9").on(next_board::unix_now()), "given back here at once");
        assert_eq!(b.pane_remote("pane_9", key(false)), Err("control is off".into()));

        core.say(json!({"paneCtl": {"pane": {"id": "pane_9"}, "controlled": {"until": until_at}}}));
        until("on once more", || b.pane_control("pane_9").on(next_board::unix_now()));
        core.close("pane_9", json!({"reason": "closed"}));
        until("ended by the close", || !b.pane_control("pane_9").on(next_board::unix_now()));

        assert_eq!(b.set_pane_control("pane_6", true), Err("That pane's Mac can't be controlled from here.".into()));
    }

    /// No device key (a board that never paired): on is asked, then refused in words, and nothing is signed.
    #[test]
    fn control_with_no_device_key_is_refused_in_words() {
        let core = Core::new(false);
        core.listed.lock().unwrap()["panes"].as_array_mut().unwrap().push(json!({"id": "pane_9", "extension": {"id": "screen"},
            "open": "live", "state": "STATE_OPEN", "format": "PANE_FORMAT_VIDEO", "machine": {"name": "mac-m4"}}));
        let mut b = LiveBoard::open(&core.url, "tok");
        until("the panes", || b.panes().len() == 4);
        b.set_pane_control("pane_9", true).unwrap();
        until("the refusal", || b.pane_control("pane_9").problem(next_board::unix_now()).is_some());
        let c = b.pane_control("pane_9");
        assert!(!c.on(next_board::unix_now()) && !c.asking(next_board::unix_now()));
        assert!(c.problem(next_board::unix_now()).unwrap().contains("no key of its own"), "{c:?}");
    }

    #[test]
    fn a_pane_whose_node_went_is_away_and_says_so() {
        let (core, mut b) = open();
        let t = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        core.close("pane_6", json!({"reason": "node_gone"}));
        until("the refusal", || b.pane_answer(t) == Some(PaneAnswer::Refused("The machine's node went offline.".into())));
        assert_eq!(b.panes()[0].state, pb::pane::State::STATE_AWAY);
    }

    #[test]
    fn no_answer_in_time_lapses_and_a_late_one_answers_nothing() {
        let (core, mut b) = open();
        // (only this test shortens the wait: the others get the real 20 s, so a slow, busy machine can't lapse them)
        let within = Duration::from_millis(1500);
        b.shared.inputs.lock().unwrap().within = Some(within);
        let t = b.pane_input("pane_6", tap()).unwrap();
        core.next_up();
        let v = b.version();
        std::thread::sleep(within / 2);
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Waiting));
        until("its time to run out", || b.pane_answer(t) == Some(PaneAnswer::Lapsed));
        assert!(b.version() > v, "the view draws again");
        let next = b.pane_input("pane_7", tap()).unwrap();
        core.next_up();
        core.say(set(1, with("/1/input/actions/buttons/0/title", json!("Late"))));
        until("the late content", || blocks(&b, 0)[1]["input"]["actions"]["buttons"][0]["title"] == json!("Late"));
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Lapsed), "lapsed stays lapsed");
        assert_eq!(b.pane_answer(next), Some(PaneAnswer::Waiting), "another pane's isn't its");
        assert!(b.pane_input("pane_6", tap()).is_ok(), "lapsed, its block takes another");
        assert_eq!(ANSWER_WITHIN, Duration::from_secs(20), "the window everything else gets, tests too");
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
        // a board's items edited by their id
        let p = edited(&p, &json!([{"putItems": {"items": [{"board": {"id": "ENG-1", "title": "Keeper", "state": "Done"}}]}}])).unwrap();
        let snap = serde_json::to_value(p.snapshot.as_option().unwrap()).unwrap();
        assert_eq!(snap["board"]["items"][0]["state"], json!("Done"));
        assert_eq!(snap["format"], json!("PANE_FORMAT_BOARD"));
        assert_eq!(number(&json!("12")), Some(12));
        assert_eq!(number(&Value::Null), Some(0));
    }

    #[test]
    fn a_block_is_found_by_its_name_inside_stacks_and_tabs() {
        let c = content();
        assert_eq!(block_in(&c, "go"), Some(&c[1]));
        assert_eq!(block_in(&c, "inner"), Some(&c[5]["layout"]["stack"]["children"][0]));
        assert_eq!(block_in(&c, "deep"), Some(&c[6]["layout"]["tabs"]["tabs"][0]["children"][0]));
        assert_eq!(block_in(&c, "x"), None, "a tab's id isn't a block's name");
        assert_eq!(block_in(&c, "nope"), None);
        assert_eq!(block_in(&Value::Null, "go"), None);
    }
}
