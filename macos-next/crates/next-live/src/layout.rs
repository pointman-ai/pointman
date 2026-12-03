//! This device's layout in core, as far as agents arrange it (VEL-85; docs/dev/panes.md, "Agents drive panes"; Swift's
//! LayoutSync). It's read with everything (GetPaneLayout: this device's own, unless it shares) and moved on by
//! `layout.updated`, which core sends only to the apps that use that layout, after an agent's `open_pane`,
//! `move_pane`, `close_pane` or `set_pane`, or another of your devices that shares it. What an agent changed
//! (next_board::arranged) waits for the app (`take_arranged`), as your settings allow (`app.panes.agents`,
//! `app.panes.blocked`). A pane the person closes here goes from core's layout too (UpdatePaneLayout at the version
//! read; a 409 reads it again, up to 3 times), so `read_pane_layout` shows the agent what's on the screen; only from a
//! device's layout, never the shared one a token with no device reads (VEL-139).
//!
//! GetPaneLayout isn't one of the client's reads: core gives the first device to read it the layout from before
//! panes went per device (`claim`), so it's held as a write is (guard.rs). With writes held to a thread or none,
//! there's no layout read: the first `layout.updated` is all there is, and every pane someone opened in it counts as
//! new (the app doesn't open one it shows already). Only the front tab is followed, the one Next saves (MB-1065).

use std::sync::Arc;

use next_board::arranged::{self, Arranged};
use pointman_client::Client;
use serde_json::{Map, Value, json};

use crate::writes::{Work, send_work, words};
use crate::{Shared, State, call, call_as};

/// how many times a save tries again when another device or an agent saved first
const TRIES: usize = 3;

#[derive(Default)]
pub(crate) struct Layout {
    /// this device's layout as core last said it (GetPaneLayout, layout.updated, a save's answer); None until heard
    now: Option<Value>,
    /// what agents changed since the app last took it
    pending: Vec<Arranged>,
    /// the extensions' panes asked of core and not answered yet, by what they are (`arranged::key`; pane_open.rs)
    pub(crate) asking: std::collections::HashSet<String>,
    /// the shells opened for agents' panes, and the terminals they opened as (agent_shell.rs)
    pub(crate) shells: crate::agent_shell::Shells,
    /// VEL-103: the windows this device last saved (`save`), until core's answer: its own `layout.updated` for them
    /// changes nothing here
    sent: Option<Value>,
    /// VEL-103: the log's line for the last GetPaneLayout (`read_as`), so a launch says it once and again only when it
    /// changes (sharing turned on or off)
    said: Option<String>,
}

/// GetPaneLayout, with everything: the layout to follow from (and, read again after a break, what agents changed
/// meanwhile). Held (writes to a thread or none): no layout, and no error.
pub(crate) fn read(shared: &Shared, client: &Client) -> Result<(), String> {
    match call_as::<Value>(client, "GetPaneLayout", json!({})) {
        Ok(got) => {
            let layout = got.get("layout").cloned().unwrap_or_else(|| json!({}));
            say(shared, read_as(Some(&layout)));
            heard(shared, layout);
            Ok(())
        }
        Err(pointman_client::Error::Withheld(_)) => {
            say(shared, read_as(None));
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// VEL-103: the log's line for what core read this app's layout as (`layout`, GetPaneLayout's; None: the read was held),
/// whether saving to core is on or off, so the device a save would go to is known before one goes: this Mac's own
/// device, the layout your devices that share use, or no device's (the shared one the CLI and nodes use, never saved
/// over: `a_devices`).
fn read_as(layout: Option<&Value>) -> String {
    let Some(layout) = layout else {
        return "core layout read: held (writes go to a thread or none), so no device is known and nothing is saved"
            .into();
    };
    let Some(d) = layout.get("device").filter(|d| d.is_object()) else {
        return format!(
            "core layout read: no device (the shared layout the CLI and nodes use), version {}: nothing is saved over it",
            arranged::version(layout)
        );
    };
    let word = |k: &str| d.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("?");
    let shares = d.get("shares").and_then(Value::as_bool).unwrap_or(false);
    format!(
        "core layout read: device {} \"{}\", shares {}, version {}",
        word("id"),
        word("name"),
        if shares { "on (the layout your devices that share use)" } else { "off (its own layout)" },
        arranged::version(layout)
    )
}

/// The read's line in the log (`read_as`), unless it's the line said last.
fn say(shared: &Shared, line: String) {
    let mut st = shared.state.lock().unwrap();
    if st.layout.said.as_ref() != Some(&line) {
        eprintln!("pointman-next: {line}");
        st.layout.said = Some(line);
    }
}

/// `layout.updated`'s layout (the event's payload, as JSON).
pub(crate) fn updated(shared: &Shared, layout: Option<Value>) {
    if let Some(l) = layout {
        heard(shared, l);
    }
}

/// Core's layout as it is now: kept, unless an older one than what's here; what an agent changed in it waits for the
/// app. A change you made (another of your devices that shares it, or a save from here) opens nothing here, but a pane
/// it took out still closes.
fn heard(shared: &Shared, layout: Value) {
    let mut st = shared.state.lock().unwrap();
    let before = st.layout.now.take();
    if before.as_ref().is_some_and(|b| arranged::version(b) > arranged::version(&layout)) {
        st.layout.now = before;
        return;
    }
    // VEL-103: this device's own save coming back: what's on the screen already, nothing to open or close
    if st.layout.sent.as_ref().is_some_and(|w| Some(w) == layout.get("windows")) {
        st.layout.now = Some(layout);
        return;
    }
    let mine = !st.me_id.is_empty() && arranged::updated_by(&layout) == Some(st.me_id.as_str());
    let values = st.config.as_ref().map(|c| c.values.clone()).unwrap_or_default();
    let changes = arranged::changes(before.as_ref(), &layout);
    let some = !changes.is_empty();
    for c in changes {
        match &c {
            Arranged::Open { by, .. } if mine || !arranged::allowed(&values, by) => continue,
            _ => st.layout.pending.push(c),
        }
    }
    st.layout.now = Some(layout);
    drop(st);
    if some {
        shared.changed();
    }
}

/// VEL-103: this device's own panels (`root`, the front tab's tree) saved to core, as Swift's LayoutSync saves: on the
/// writer in its turn, at the version read; nothing when core has the same already. Saved first by another of your
/// devices, or with no layout of its own yet: this goes on top. By an agent (an open_pane just before): theirs stays,
/// and the panel it opens here (VEL-85) is in the next save. False: core's layout isn't read yet (writes held, or not
/// loaded), so the app tries again.
pub(crate) fn save(shared: &Arc<Shared>, client: &Client, root: Value) -> bool {
    {
        let st = shared.state.lock().unwrap();
        let Some(now) = st.layout.now.as_ref() else { return false };
        // never over the shared layout the CLI and nodes use, read by a token with no device (Next's first launch,
        // before core has its key, or a key core refused): not taken, so the app asks again once core says a device
        if !a_devices(now) {
            if !NO_DEVICE_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                eprintln!("pointman-next: panels not saved to core: core read this app's layout as no device's (the shared one)");
            }
            return false;
        }
        if arranged::front_root(now) == Some(&root) {
            return true;
        }
    }
    send_work(shared, client, Work::Run {
        run: Box::new(move |shared, client| {
            for _ in 0..TRIES {
                let (now, me) = {
                    let st = shared.state.lock().unwrap();
                    (st.layout.now.clone(), st.me_id.clone())
                };
                let Some(now) = now.filter(a_devices) else { return Ok(Value::Null) };
                if arranged::front_root(&now) == Some(&root) {
                    return Ok(Value::Null);
                }
                let windows = arranged::with_front_root(&now, &root);
                shared.state.lock().unwrap().layout.sent = Some(windows.clone());
                let req = json!({"version": arranged::version(&now), "windows": windows});
                match call::<Value>(client, "UpdatePaneLayout", req) {
                    Ok(v) => return Ok(v),
                    Err(e) if e.contains("409") || e.contains("conflict") => {
                        read(shared, client)?;
                        let st = shared.state.lock().unwrap();
                        let by = st.layout.now.as_ref().and_then(|l| arranged::updated_by(l).map(str::to_string));
                        let version = st.layout.now.as_ref().map(arranged::version).unwrap_or(0);
                        // an agent's change: theirs stays (the app opens its panel, then saves again)
                        if version != 0 && by.is_some_and(|b| b != me) {
                            return Ok(Value::Null);
                        }
                    }
                    Err(e) => return Err(e),
                }
            }
            Err("another device kept saving first".into())
        }),
        back: Box::new(|st: &mut State, e: &str| {
            st.layout.sent = None;
            Some(format!("Couldn't save your panels to core: {}", words(e)))
        }),
        took: Box::new(|st: &mut State, v: Value| {
            st.layout.sent = None;
            let Some(l) = v.get("layout").filter(|l| l.is_object()) else { return };
            eprintln!("pointman-next: {}", saved_to(l));
            if st.layout.now.as_ref().is_none_or(|now| arranged::version(l) >= arranged::version(now)) {
                st.layout.now = Some(l.clone());
            }
        }),
    });
    true
}

/// said once a launch: a save that wasn't taken because core read the layout as no device's
static NO_DEVICE_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// VEL-103: the log's line for a save core took (`layout`, its answer): the device it went to, so the first save on a
/// real board can be checked against `read_pane_layout` (that device's panes are these, the Mac app's are as they were).
fn saved_to(layout: &Value) -> String {
    let d = layout.get("device");
    let word = |k: &str| d.and_then(|d| d.get(k)).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("?");
    let shares = d.and_then(|d| d.get("shares")).and_then(Value::as_bool).unwrap_or(false);
    format!(
        "panels saved to core as device {} \"{}\"{}, version {}",
        word("id"),
        word("name"),
        if shares { " (the layout your devices that share use)" } else { " (its own layout)" },
        arranged::version(layout)
    )
}

/// VEL-103: whether core read this layout as a device's (its `device`: this Mac's own, or the one your devices that share
/// use), not the shared one a token with no device reads (panes.py's `device_of`, unset `device`).
fn a_devices(layout: &Value) -> bool {
    layout.get("device").is_some_and(Value::is_object)
}

pub(crate) fn take(shared: &Shared) -> Vec<Arranged> {
    std::mem::take(&mut shared.state.lock().unwrap().layout.pending)
}

/// The person closed a panel an agent opened (`spec`): this device's layout without it, saved on the writer in its
/// turn, at the version read then. Not in the layout (gone already): nothing goes. VEL-139: as a save, only over a
/// layout core read as a device's (`a_devices`); read as no device's, the shared one the CLI and nodes use stays as it
/// is, and the pane closes on this Mac only.
pub(crate) fn closed(shared: &Arc<Shared>, client: &Client, spec: &Map<String, Value>) {
    let ours = |l: &Value| a_devices(l) && arranged::without(l, spec).is_some();
    if !shared.state.lock().unwrap().layout.now.as_ref().is_some_and(ours) {
        return;
    }
    let spec = spec.clone();
    send_work(shared, client, Work::Run {
        run: Box::new(move |shared, client| {
            for _ in 0..TRIES {
                let now = shared.state.lock().unwrap().layout.now.clone();
                let Some(now) = now.filter(a_devices) else { return Ok(Value::Null) };
                let Some(after) = arranged::without(&now, &spec) else { return Ok(Value::Null) };
                let req = json!({"version": arranged::version(&now), "windows": arranged::windows(&after)});
                match call::<Value>(client, "UpdatePaneLayout", req) {
                    Ok(v) => return Ok(v),
                    // saved first by another device or an agent: theirs, then this on top of it
                    Err(e) if e.contains("409") || e.contains("conflict") => read(shared, client)?,
                    Err(e) => return Err(e),
                }
            }
            Err("another device or an agent kept saving first".into())
        }),
        back: Box::new(|_: &mut State, e: &str| Some(format!("Couldn't take that pane off your layout in core: {}", words(e)))),
        took: Box::new(|st: &mut State, v: Value| {
            let Some(l) = v.get("layout").filter(|l| l.is_object()) else { return };
            if st.layout.now.as_ref().is_none_or(|now| arranged::version(l) >= arranged::version(now)) {
                st.layout.now = Some(l.clone());
            }
        }),
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use next_board::arranged::Arranged;
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn page(url: &str, by: &str) -> Value {
        json!({"kind": "page", "url": url, "channel": "ch_28818", "opened_by": by})
    }

    /// this Mac's layout at `version`, saved by `by` (a member's id), its panes `panes` side by side
    fn layout(version: i64, by: &str, panes: &[Value]) -> Value {
        let root = match panes {
            [] => json!({}),
            [one] => json!({"pane": one}),
            many => json!({"split": {"axis": "AXIS_H", "children": many.iter().map(|p| json!({"pane": p})).collect::<Vec<_>>()}}),
        };
        json!({"version": version, "updatedBy": {"id": by}, "windows": [{"tab": 0, "tabs": [{"title": "Panes", "root": root}]}]})
    }

    /// `l` as core reads it for a device of yours: this Mac's own, or (`shares`) the one your devices that share use
    fn on_device(mut l: Value, shares: bool) -> Value {
        l["device"] = json!({"id": "dev_9", "name": "James's Mac mini", "shares": shares});
        l
    }

    struct Core {
        /// what GetPaneLayout answers
        layout: Mutex<Value>,
        /// your settings' values (GetConfig)
        values: Mutex<Value>,
        /// what UpdatePaneLayout was sent, in order
        saves: Mutex<Vec<Value>>,
        /// UpdatePaneLayout says 409 this many times first
        conflicts: AtomicI64,
        /// GetPaneLayout was asked
        read: AtomicBool,
    }

    fn core(start: Value) -> (Arc<Core>, String, next_device::stand_in::Seen) {
        let c = Arc::new(Core {
            layout: Mutex::new(start),
            values: Mutex::new(json!({})),
            saves: Mutex::default(),
            conflicts: AtomicI64::new(0),
            read: AtomicBool::new(false),
        });
        let k = c.clone();
        let (url, seen) = next_device::stand_in::core(move |method, path, body| {
            let route = path.split_once('?').map(|(r, _)| r).unwrap_or(path);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/layout") => {
                    k.read.store(true, Ordering::SeqCst);
                    (200, json!({"layout": k.layout.lock().unwrap().clone()}))
                }
                ("PATCH", "/v1/workspaces/ws_1/layout") => {
                    let body = body.clone();
                    k.saves.lock().unwrap().push(body.clone());
                    if k.conflicts.fetch_sub(1, Ordering::SeqCst) > 0 {
                        // an agent saved first: its layout is a version on
                        let mut l = k.layout.lock().unwrap();
                        l["version"] = json!(l["version"].as_i64().unwrap_or(0) + 1);
                        return (409, json!({"error": {"code": "conflict", "message": "the layout is at a newer version now: read it again"}}));
                    }
                    let mut l = k.layout.lock().unwrap();
                    let v = l["version"].as_i64().unwrap_or(0) + 1;
                    let device = l.get("device").cloned();
                    *l = json!({"version": v, "updatedBy": {"id": "mem_2"}, "windows": body["windows"].clone()});
                    if let Some(d) = device {
                        l["device"] = d;
                    }
                    (200, json!({"layout": l.clone()}))
                }
                ("GET", "/v1/me/config") => (200, json!({"config": {"version": 1, "values": k.values.lock().unwrap().clone()}})),
                _ => (200, json!({})),
            }
        });
        (c, url, seen)
    }

    fn board(url: &str, writes: Writes) -> LiveBoard {
        LiveBoard::with_client(pointman_client::Client::new(url, "tok").with_writes(writes.clone())).with_writes(writes)
    }

    /// an event from the stream, as core sends it
    fn hear(b: &LiveBoard, e: Value) {
        crate::apply(&b.shared, serde_json::from_value::<next_board::pb::Event>(e).unwrap());
    }

    /// the layout.updated core sends after an agent's open_pane
    fn event(l: &Value) -> Value {
        json!({"layoutUpdated": {"layout": l}})
    }

    /// the version of the layout the board holds
    fn held(b: &LiveBoard) -> Option<i64> {
        b.shared.state.lock().unwrap().layout.now.as_ref().map(next_board::arranged::version)
    }

    fn setting(b: &LiveBoard, key: &str) -> Option<Value> {
        b.shared.state.lock().unwrap().config.as_ref().and_then(|c| c.values.get(key).cloned())
    }

    #[test]
    fn an_agents_page_and_its_close_reach_the_app_once_each() {
        let pr = page("https://github.com/pointman-ai/pointman/pull/42", "velocity");
        let (core, url, _) = core(layout(3, "mem_2", &[json!({"kind": "channel", "channel": "ch_28818"})]));
        let mut b = board(&url, Writes::All);
        until("the layout read", || core.read.load(Ordering::SeqCst) && held(&b) == Some(3));
        assert_eq!(b.take_arranged(), vec![], "what was there at launch isn't new");
        hear(&b, event(&layout(4, "mem_20805", &[json!({"kind": "channel", "channel": "ch_28818"}), pr.clone()])));
        let got = b.take_arranged();
        assert_eq!(got, vec![Arranged::Open { spec: pr.as_object().cloned().unwrap(), by: "velocity".into() }]);
        assert_eq!(b.take_arranged(), vec![], "taken once");
        // an older layout coming late changes nothing
        hear(&b, event(&layout(2, "mem_20805", &[])));
        assert_eq!(b.take_arranged(), vec![]);
        hear(&b, event(&layout(5, "mem_20805", &[json!({"kind": "channel", "channel": "ch_28818"})])));
        assert_eq!(b.take_arranged(), vec![Arranged::Close { spec: pr.as_object().cloned().unwrap() }]);
    }

    /// MB-1065: at launch, what an agent added while Next was closed opens, from the front tab only: a back tab's
    /// agent pages (James's stale tab 0) never come back.
    #[test]
    fn a_launch_opens_an_agents_panes_from_the_front_tab_only() {
        let (stale, fresh) = (page("https://a.test", "spark-pm"), page("https://b.test", "boardsmith"));
        let l = json!({"version": 9, "updatedBy": {"id": "mem_20805"}, "windows": [{"tab": 1, "tabs": [
            {"title": "Panes", "root": {"pane": stale}},
            {"title": "Rust plan", "root": {"pane": fresh.clone()}}]}]});
        let (_core, url, _) = core(l);
        let mut b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(9));
        assert_eq!(b.take_arranged(), vec![Arranged::Open { spec: fresh.as_object().cloned().unwrap(), by: "boardsmith".into() }]);
    }

    #[test]
    fn your_own_change_opens_nothing_and_your_settings_hold_agents_back() {
        let (core, url, _) = core(layout(1, "mem_2", &[]));
        let mut b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(1));
        // another of your devices that shares it: yours, not an agent's
        hear(&b, event(&layout(2, "mem_2", &[page("https://a.test", "velocity")])));
        assert_eq!(b.take_arranged(), vec![]);
        // agents turned off: velocity's next page doesn't open, a workflow's does
        *core.values.lock().unwrap() = json!({"app.panes.agents": false});
        hear(&b, json!({"configUpdated": {}}));
        until("the settings read", || setting(&b, next_board::arranged::AGENTS_KEY) == Some(json!(false)));
        hear(&b, event(&layout(3, "mem_20805", &[page("https://a.test", "velocity"), page("https://b.test", "velocity"), page("https://c.test", "board")])));
        let got = b.take_arranged();
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(matches!(&got[0], Arranged::Open { by, .. } if by == "board"));
        // on again, but cairn blocked
        *core.values.lock().unwrap() = json!({"app.panes.blocked": ["@cairn"]});
        hear(&b, json!({"configUpdated": {}}));
        until("the settings read again", || setting(&b, next_board::arranged::BLOCKED_KEY).is_some());
        hear(&b, event(&layout(4, "mem_20805", &[page("https://a.test", "velocity"), page("https://b.test", "velocity"), page("https://c.test", "board"), page("https://d.test", "cairn"), page("https://e.test", "velocity")])));
        let got = b.take_arranged();
        assert_eq!(got, vec![Arranged::Open { spec: page("https://e.test", "velocity").as_object().cloned().unwrap(), by: "velocity".into() }]);
    }

    #[test]
    fn a_pane_closed_here_goes_from_cores_layout_at_its_version_and_again_after_a_409() {
        let (a, b_) = (page("https://a.test", "velocity"), page("https://b.test", "velocity"));
        let (core, url, _) = core(on_device(layout(7, "mem_20805", &[a.clone(), b_.clone()]), false));
        core.conflicts.store(1, Ordering::SeqCst);
        let mut b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(7));
        b.arranged_closed(a.as_object().unwrap());
        until("the save", || core.saves.lock().unwrap().len() == 2);
        let saves = core.saves.lock().unwrap().clone();
        assert_eq!(saves[0]["version"], json!(7));
        assert_eq!(saves[1]["version"], json!(8), "read again after the 409, sent at its version");
        assert_eq!(saves[1]["windows"][0]["tabs"][0]["root"], json!({"pane": b_}), "the split folds to what's left");
        until("the answer kept", || held(&b) == Some(9));
        assert_eq!(b.take_refused(), Vec::<String>::new());
        // closed again (gone already): nothing goes
        b.arranged_closed(a.as_object().unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(core.saves.lock().unwrap().len(), 2);
    }

    /// VEL-139: read as no device's (the shared layout the CLI and nodes use), a pane closed here closes on this Mac
    /// only: nothing is sent, and nothing says it failed.
    #[test]
    fn a_pane_closed_here_leaves_the_shared_layout_alone_when_core_names_no_device() {
        let (a, b_) = (page("https://a.test", "velocity"), page("https://b.test", "velocity"));
        let (core, url, seen) = core(layout(7, "mem_20805", &[a.clone(), b_.clone()]));
        let mut b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(7));
        b.arranged_closed(a.as_object().unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert!(core.saves.lock().unwrap().is_empty(), "nothing sent over the shared layout");
        assert!(!seen.lock().unwrap().iter().any(|(m, p, _)| m == "PATCH" && p.contains("/layout")));
        assert_eq!(b.take_refused(), Vec::<String>::new());
        assert_eq!(held(&b), Some(7), "core's layout as it was read");
    }

    /// VEL-139: read as the layout your devices that share use (this Mac is a device that shares), a pane closed here
    /// goes from it, as a save does: it's this device's layout too.
    #[test]
    fn a_pane_closed_here_goes_from_the_layout_your_devices_share_when_this_mac_shares() {
        let (a, b_) = (page("https://a.test", "velocity"), page("https://b.test", "velocity"));
        let (core, url, _) = core(on_device(layout(3, "mem_20805", &[a.clone(), b_.clone()]), true));
        let mut b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(3));
        b.arranged_closed(a.as_object().unwrap());
        until("the save", || core.saves.lock().unwrap().len() == 1);
        let saves = core.saves.lock().unwrap().clone();
        assert_eq!(saves[0]["version"], json!(3));
        assert_eq!(saves[0]["windows"][0]["tabs"][0]["root"], json!({"pane": b_}));
        until("the answer kept", || held(&b) == Some(4));
        assert_eq!(b.take_refused(), Vec::<String>::new());
    }

    #[test]
    fn a_scratch_only_board_reads_no_layout_and_saves_none_but_follows_the_events() {
        let a = page("https://a.test", "velocity");
        let (core, url, seen) = core(layout(3, "mem_20805", &[a.clone()]));
        let mut b = board(&url, Writes::Thread("ch_43983".into()));
        until("everything loaded", || b.loaded());
        assert!(!core.read.load(Ordering::SeqCst), "GetPaneLayout claims a layout: held");
        hear(&b, event(&layout(4, "mem_20805", &[a.clone()])));
        assert_eq!(b.take_arranged(), vec![Arranged::Open { spec: a.as_object().cloned().unwrap(), by: "velocity".into() }], "no layout before: what's in it is new");
        b.arranged_closed(a.as_object().unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert!(core.saves.lock().unwrap().is_empty(), "UpdatePaneLayout never left the Mac");
        assert!(!seen.lock().unwrap().iter().any(|(m, p, _)| m == "PATCH" && p.contains("/layout")));
    }

    /// VEL-103: the log names the device a save went to, and whether it's that device's own layout or the shared one.
    #[test]
    fn a_save_logs_the_device_it_went_to() {
        let own = json!({"version": 5, "device": {"id": "dev_9", "name": "macbook-pro-3", "shares": false}});
        assert_eq!(super::saved_to(&own), "panels saved to core as device dev_9 \"macbook-pro-3\" (its own layout), version 5");
        let shared = json!({"version": 6, "device": {"id": "dev_9", "name": "macbook-pro-3", "shares": true}});
        assert!(super::saved_to(&shared).contains("(the layout your devices that share use)"));
        assert_eq!(super::saved_to(&json!({"version": 1})), "panels saved to core as device ? \"?\" (its own layout), version 1");
    }

    /// VEL-103: your panels go to core only over a layout core read as this device's; read as no device's (the shared
    /// one the CLI and nodes use), nothing is sent and the app is told it wasn't taken, so it asks again later.
    #[test]
    fn your_panels_are_saved_only_over_a_layout_core_read_as_this_devices() {
        let thread = json!({"kind": "channel", "channel": "ch_28818"});
        let root = json!({"split": {"axis": "AXIS_H", "ratio": 0.6, "children": [{"pane": thread.clone()}, {"pane": {"kind": "inbox"}}]}});
        let (core, url, _) = core(layout(3, "mem_2", &[thread.clone()]));
        let mut b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(3));
        assert!(!b.save_layout(root.clone()), "read with no device: the shared layout, not taken");
        std::thread::sleep(Duration::from_millis(300));
        assert!(core.saves.lock().unwrap().is_empty(), "nothing sent over the shared layout");
        // core now reads it as this Mac's own device
        let mut own = layout(4, "mem_2", &[thread.clone()]);
        own["device"] = json!({"id": "dev_7", "name": "James's Mac mini"});
        *core.layout.lock().unwrap() = own.clone();
        hear(&b, event(&own));
        until("this device's layout held", || held(&b) == Some(4));
        assert_eq!(b.take_arranged(), vec![], "your own layout: nothing to open");
        assert!(b.save_layout(root.clone()));
        until("the save", || core.saves.lock().unwrap().len() == 1);
        let saves = core.saves.lock().unwrap().clone();
        assert_eq!(saves[0]["version"], json!(4), "at the version read");
        assert_eq!(saves[0]["windows"][0]["tabs"][0]["root"], root, "your panels as the front tab");
        until("the answer kept", || held(&b) == Some(5));
        // its own save coming back as layout.updated: nothing opens or closes
        let back = core.layout.lock().unwrap().clone();
        hear(&b, event(&back));
        assert_eq!(b.take_arranged(), vec![]);
        assert!(b.save_layout(root.clone()), "core has the same already: taken, nothing sent");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(core.saves.lock().unwrap().len(), 1);
        assert_eq!(b.take_refused(), Vec::<String>::new());
    }

    /// VEL-103: the log says which device core read this app's layout as (id, name, shares), as no device's, or that the
    /// read was held.
    #[test]
    fn the_layout_read_logs_the_device_core_named() {
        let own = json!({"version": "12", "device": {"id": "dev_9", "name": "mac-m4"}});
        assert_eq!(
            super::read_as(Some(&own)),
            "core layout read: device dev_9 \"mac-m4\", shares off (its own layout), version 12"
        );
        let shares = json!({"version": 4, "device": {"id": "dev_4", "name": "macbook-pro-3", "shares": true}});
        assert_eq!(
            super::read_as(Some(&shares)),
            "core layout read: device dev_4 \"macbook-pro-3\", shares on (the layout your devices that share use), version 4"
        );
        assert_eq!(
            super::read_as(Some(&json!({"version": 3}))),
            "core layout read: no device (the shared layout the CLI and nodes use), version 3: nothing is saved over it"
        );
        assert_eq!(
            super::read_as(Some(&json!({}))),
            "core layout read: no device (the shared layout the CLI and nodes use), version 0: nothing is saved over it"
        );
        assert!(super::read_as(None).starts_with("core layout read: held"));
    }

    fn said(b: &LiveBoard) -> Option<String> {
        b.shared.state.lock().unwrap().layout.said.clone()
    }

    /// VEL-103: a launch's first layout read says the device in the log before anything is saved, and sends nothing
    /// itself (the app's switch, POINTMAN_NEXT_CORE_LAYOUT, isn't asked); a read that's held says that instead.
    #[test]
    fn a_launchs_layout_read_names_the_device_before_any_save() {
        let mut own = layout(12, "mem_2", &[]);
        own["device"] = json!({"id": "dev_9", "name": "mac-m4", "shares": false});
        let (k, url, seen) = core(own);
        let b = board(&url, Writes::All);
        until("the layout read", || held(&b) == Some(12));
        assert_eq!(
            said(&b).as_deref(),
            Some("core layout read: device dev_9 \"mac-m4\", shares off (its own layout), version 12")
        );
        std::thread::sleep(Duration::from_millis(300));
        assert!(k.saves.lock().unwrap().is_empty(), "the read saves nothing");
        assert!(!seen.lock().unwrap().iter().any(|(m, p, _)| m == "PATCH" && p.contains("/layout")));

        let (k, url, _) = core(layout(3, "mem_2", &[]));
        let b = board(&url, Writes::Thread("ch_43983".into()));
        until("the held read said", || said(&b).is_some());
        assert_eq!(said(&b), Some(super::read_as(None)));
        assert!(!k.read.load(Ordering::SeqCst), "GetPaneLayout claims a layout: held, not asked");
    }
}
