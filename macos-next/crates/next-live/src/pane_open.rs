//! An extension's pane asked for from here (VEL-85, for VEL-89's pane panels): a panel shows a layout's pane
//! (`{extension, open, target, machine?, thread?}`, an agent's open_pane or a layout kept from before) and no pane the
//! board lists is it, so it asks core to open one (CreatePane), as Swift's PaneHub does once a pane panel shows. Core
//! starts it on a machine whose node runs the extension (the spec's, if it names one) and answers with the pane, which
//! is listed here at once; its content comes on the stream (panes.rs). One asking per pane at a time: a panel drawn
//! again while core hasn't answered asks nothing more. A refusal says why (`take_refused`). A write: held as every
//! other is (guard.rs; `Board::open_pane` checks the board's own writes first).

use std::sync::Arc;

use next_board::arranged;
use next_board::pb;
use pointman_client::Client;
use serde_json::{Map, Value, json};

use crate::Shared;
use crate::writes::{Job, send, words};

/// CreatePane's request for a layout's pane, or why there's none: it names no extension.
pub(crate) fn request(spec: &Map<String, Value>) -> Result<Value, String> {
    let word = |k: &str| spec.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let ext = word("extension").ok_or("That pane names no extension.")?;
    let mut req = json!({"extension": {"id": ext}});
    if let Some(open) = word("open") {
        req["open"] = json!(open);
    }
    if let Some(t) = spec.get("target").filter(|t| t.is_object()) {
        req["target"] = t.clone();
    }
    // a machine by id (machine_4) or by name (mac-m4)
    if let Some(m) = word("machine") {
        req["machine"] = if m.starts_with("machine_") { json!({"id": m}) } else { json!({"name": m}) };
    }
    // (a panel kept on this Mac names its channel `thread`: VEL-186)
    if let Some(t) = word("channel").or_else(|| word("thread")) {
        let id = if t.starts_with("ch_") { t.to_string() } else { format!("ch_{t}") };
        req["context"] = json!({"channel": {"id": id}});
    }
    Ok(req)
}

/// Asks core to open `spec`'s pane, unless it's being asked for already.
pub(crate) fn open(shared: &Arc<Shared>, client: &Client, spec: &Map<String, Value>) -> Result<(), String> {
    let req = request(spec)?;
    let key = arranged::key(spec);
    if !shared.state.lock().unwrap().layout.asking.insert(key.clone()) {
        return Ok(());
    }
    let ext = req["extension"]["id"].as_str().unwrap_or_default().to_string();
    let k2 = key.clone();
    send(shared, client, Job {
        method: "CreatePane",
        req,
        late: None,
        back: Box::new(move |st, e| {
            st.layout.asking.remove(&key);
            Some(format!("Couldn't open {ext}'s pane: {}", words(e)))
        }),
        took: Box::new(move |st, v| {
            st.layout.asking.remove(&k2);
            let Ok(r) = serde_json::from_value::<pb::CreatePaneResponse>(v) else { return };
            if let Some(p) = r.pane.into_option()
                && !st.panes.iter().any(|q| q.id == p.id)
            {
                st.panes.push(p);
            }
        }),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::Board;
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use super::*;
    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_layouts_pane_asks_core_for_what_it_names() {
        let spec = m(json!({"kind": "extension", "extension": "linear", "open": "board", "target": {"project": "ALA"}, "thread": "ch_28818", "opened_by": "cairn", "state": {"x": 1}}));
        assert_eq!(request(&spec), Ok(json!({"extension": {"id": "linear"}, "open": "board", "target": {"project": "ALA"}, "context": {"channel": {"id": "ch_28818"}}})));
        assert_eq!(request(&m(json!({"extension": "blender", "open": "preview", "machine": "machine_4"}))), Ok(json!({"extension": {"id": "blender"}, "open": "preview", "machine": {"id": "machine_4"}})));
        assert_eq!(request(&m(json!({"extension": "blender", "machine": "mac-m4", "thread": 40}))), Ok(json!({"extension": {"id": "blender"}, "machine": {"name": "mac-m4"}})), "a thread that isn't words is left out");
        assert_eq!(request(&m(json!({"kind": "extension", "open": "board"}))), Err("That pane names no extension.".to_string()));
    }

    fn core() -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(|method, path, body| {
            let route = path.split_once('?').map(|(r, _)| r).unwrap_or(path);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("POST", "/v1/workspaces/ws_1/panes") if body["extension"]["id"] == "linear" => {
                    (200, json!({"pane": {"id": "pane_12", "extension": {"id": "linear"}, "open": "board", "state": "STATE_OPENING"}}))
                }
                ("POST", "/v1/workspaces/ws_1/panes") => (422, json!({"error": {"code": "invalid_request", "message": "no machine runs nope"}})),
                _ => (200, json!({})),
            }
        })
    }

    fn creates(seen: &next_device::stand_in::Seen) -> usize {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "POST" && p.starts_with("/v1/workspaces/ws_1/panes")).count()
    }

    #[test]
    fn core_opens_it_once_and_it_is_listed_at_once() {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        let spec = m(json!({"extension": "linear", "open": "board", "target": {"project": "ALA"}}));
        open(&b.shared, &b.client, &spec).unwrap();
        open(&b.shared, &b.client, &spec).unwrap();
        until("the pane listed", || b.panes().iter().any(|p| p.id.as_deref() == Some("pane_12")));
        assert_eq!(creates(&seen), 1, "asked once while core hadn't answered");
        // answered: asking again asks again (the panel still finds none: another machine, say)
        open(&b.shared, &b.client, &spec).unwrap();
        until("asked again", || creates(&seen) == 2);
        assert_eq!(b.panes().iter().filter(|p| p.id.as_deref() == Some("pane_12")).count(), 1, "listed once");
    }

    #[test]
    fn a_refusal_says_why_and_a_scratch_only_client_sends_nothing() {
        let (url, seen) = core();
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        open(&b.shared, &b.client, &m(json!({"extension": "nope", "open": "x"}))).unwrap();
        until("the refusal", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), vec!["Couldn't open nope's pane: no machine runs nope".to_string()]);
        let (url, seen2) = core();
        let w = Writes::Thread("ch_43983".into());
        let held = LiveBoard::with_client(pointman_client::Client::new(&url, "tok").with_writes(w.clone())).with_writes(w);
        until("the first load", || held.loaded());
        open(&held.shared, &held.client, &m(json!({"extension": "linear", "open": "board"}))).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(creates(&seen2), 0, "CreatePane never left the Mac");
        assert_eq!(creates(&seen), 1);
    }
}
