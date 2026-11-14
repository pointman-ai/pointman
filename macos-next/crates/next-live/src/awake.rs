//! Keep awake's writes on core (MB-782), as Swift's BoardV1+NodeSettings.swift sends them: `UpdateNodeSettings
//! {machine, settings: {keepAwake: {…}}, updateMask: "keepAwake.mode", version}`, the mask naming the one path
//! changed and the version the node last reported. Each shows here at once, then goes on the writer, in the order
//! they were made; each is sent with the version in the cache as it goes, so a second change made while the first is
//! out goes with the version the first's answer brought (Swift's `AwakeEditor.apply` waits for the one before it).
//!
//! Core's answer: the job done and the node as it wrote the file (shown, its new version), or the job waiting for a
//! node that's offline or hasn't answered ("Waits for…": the change stays shown until a nodes read brings another
//! version). A refusal puts its field back unless it's been changed again since, and says why on the page
//! (`awake_phase`): a 409 is the file changed on the machine meanwhile, a 422 its node.toml not reading or its node too
//! old.

use std::collections::HashMap;
use std::sync::Arc;

use next_board::Node;
use next_board::awake::{self, Edit, Phase};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Job, send, words};
use crate::{Shared, State};

/// What the page shows of each machine's changes.
#[derive(Default)]
pub(crate) struct AwakeState {
    /// each machine's last change, by its name
    pub(crate) phases: HashMap<String, Phase>,
    /// machines with a change out or waiting for their node: the version it was made from (a nodes read keeps the
    /// change shown until the node reports another)
    pub(crate) held: HashMap<String, Option<String>>,
    /// how many of each machine's changes are out to core
    pub(crate) out: HashMap<String, usize>,
}

impl AwakeState {
    fn sent(&mut self, machine: &str) {
        *self.out.entry(machine.to_string()).or_default() += 1;
    }

    /// One answered: whether others are still out.
    fn answered(&mut self, machine: &str) -> bool {
        let n = self.out.entry(machine.to_string()).or_default();
        *n = n.saturating_sub(1);
        *n > 0
    }
}

/// The status in a client's error ("core: 409 the file changed…"); 0 when it has none.
pub(crate) fn status(e: &str) -> u16 {
    e.strip_prefix("core: ").and_then(|r| r.get(..3)).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Core's whole message in a client's error, colons and all ("node.toml doesn't read, so nothing was changed: line
/// 2: …"), where `words` keeps only what's after the last.
pub(crate) fn message(e: &str) -> String {
    match e.strip_prefix("core: ") {
        Some(r) if status(e) != 0 => r[3..].trim().to_string(),
        _ => words(e),
    }
}

fn machine_ref(n: &Node) -> Value {
    match n.machine.as_option() {
        Some(m) if !m.id.is_empty() => json!({"id": m.id}),
        _ => json!({"name": awake::machine_name(n)}),
    }
}

/// A `[keep_awake]` field of a node, as the API's JSON has it (None: not in its file).
fn field(n: &Node, key: &str) -> Option<Value> {
    serde_json::to_value(n).ok()?.pointer(&format!("/settings/keepAwake/{key}")).cloned()
}

/// The node with a `[keep_awake]` field set (None: taken off).
fn with_field(n: &Node, key: &str, v: Option<Value>) -> Node {
    let Ok(mut j) = serde_json::to_value(n) else { return n.clone() };
    if !j["settings"].is_object() {
        j["settings"] = json!({});
    }
    if !j["settings"]["keepAwake"].is_object() {
        j["settings"]["keepAwake"] = json!({});
    }
    let keep = j["settings"]["keepAwake"].as_object_mut().unwrap();
    match v {
        Some(v) => {
            keep.insert(key.into(), v);
        }
        None => {
            keep.remove(key);
        }
    }
    serde_json::from_value(j).unwrap_or_else(|_| n.clone())
}

/// A machine's keep-awake setting changed: shown at once, core told after.
pub(crate) fn keep_awake(shared: &Arc<Shared>, client: &Client, machine: &str, edit: Edit) -> Result<(), String> {
    let (key, made) = edit.field();
    let (id, was) = {
        let mut st = shared.state.lock().unwrap();
        let Some(node) = awake::settings_node(&st.nodes, machine).cloned() else {
            return Err("This machine isn't known yet.".into());
        };
        let was = field(&node, &key);
        if let Some(n) = st.nodes.iter_mut().find(|n| n.id == node.id) {
            *n = edit.applied(&node);
        }
        st.awake.phases.insert(machine.to_string(), Phase::Saving(edit.path().into()));
        st.awake.held.entry(machine.to_string()).or_insert(node.settings_version.clone());
        st.awake.sent(machine);
        (node.id, was)
    };
    shared.changed();
    let (m1, m2) = (machine.to_string(), machine.to_string());
    let (id1, id2, id3) = (id.clone(), id.clone(), id);
    let (e1, e2) = (edit.clone(), edit);
    let again = shared.clone();
    let late: crate::writes::Late = Box::new(move |st: &State| {
        let node = st.nodes.iter().find(|n| n.id == id1)?;
        let mut req = json!({"machine": machine_ref(node), "settings": e1.settings(), "updateMask": e1.mask()});
        if let Some(v) = node.settings_version.as_ref().filter(|v| !v.is_empty()) {
            req["version"] = json!(v);
        }
        Some(("UpdateNodeSettings", req))
    });
    send(shared, client, Job {
        method: "UpdateNodeSettings",
        req: Value::Null,
        late: Some(late),
        back: Box::new(move |st, e| {
            // its field back as it was, unless it's been changed again since
            if let Some(n) = st.nodes.iter_mut().find(|n| n.id == id2)
                && field(n, &key) == made
            {
                *n = with_field(n, &key, was);
            }
            let more = st.awake.answered(&m1);
            let phase = awake::with_path(awake::refusal(status(e), &message(e)), &e2);
            if phase == Phase::Conflict {
                // what the machine has now (Swift's reload): the nodes read again
                again.want(crate::Want::Nodes);
            }
            if !more {
                st.awake.held.remove(&m1);
            }
            st.awake.phases.insert(m1, phase);
            None
        }),
        took: Box::new(move |st, v| {
            let more = st.awake.answered(&m2);
            let done = v.pointer("/job/state").and_then(|s| s.as_str()).is_none_or(|s| s == "STATE_DONE");
            let node: Option<Node> = v.get("node").cloned().and_then(|n| serde_json::from_value(n).ok()).filter(|n: &Node| n.id == id3);
            let Some(n) = node.filter(|_| done) else {
                if !more {
                    st.awake.phases.insert(m2, Phase::Queued);
                }
                return;
            };
            if let Some(c) = st.nodes.iter_mut().find(|c| c.id == n.id) {
                if more {
                    // a later change is still out: it goes with the version this answer brought, and stays shown
                    c.settings_version = n.settings_version;
                } else {
                    *c = n;
                }
            }
            if !more {
                st.awake.held.remove(&m2);
                st.awake.phases.insert(m2, Phase::Idle);
            }
        }),
    });
    Ok(())
}

/// A nodes read (ListNodes): each node as core has it, but a machine whose change is out keeps it shown, and one whose
/// change waits for its node keeps it until the node reports another version (then it's done: Swift's queued job).
pub(crate) fn merge_nodes(st: &mut State, fresh: Vec<Node>) {
    let mut out = Vec::with_capacity(fresh.len());
    for n in fresh {
        let machine = awake::machine_name(&n);
        let busy = st.awake.out.get(&machine).is_some_and(|n| *n > 0);
        let keep = match (st.awake.phases.get(&machine), st.awake.held.get(&machine)) {
            _ if busy => true,
            (Some(Phase::Queued), Some(v)) if *v == n.settings_version => true,
            (Some(Phase::Queued), _) => {
                st.awake.phases.insert(machine.clone(), Phase::Idle);
                st.awake.held.remove(&machine);
                false
            }
            _ => false,
        };
        match st.nodes.iter().find(|c| c.id == n.id).filter(|_| keep) {
            Some(c) => out.push(c.clone()),
            None => out.push(n),
        }
    }
    st.nodes = out;
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use next_board::Board;
    use next_board::awake::{Mode, Session, settings, settings_node, shown_mode};
    use serde_json::{Value, json};

    use super::*;
    use crate::LiveBoard;

    fn until(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// How the stand-in core answers the next change: write it, refuse it with a status and words, or queue it.
    #[derive(Clone)]
    enum Answer {
        Write,
        Refuse(u16, &'static str),
        Queue,
    }

    /// A stand-in core with the Air's node (mode off, version v1, you the owner): a change is answered a moment later
    /// as `answer` says, the node as it wrote it.
    fn core(answer: Arc<Mutex<Answer>>) -> (String, next_device::stand_in::Seen) {
        let node = Arc::new(Mutex::new(json!({"id": "node_2", "name": "air", "machine": {"id": "machine_16530", "name": "air"},
            "online": true, "kinds": ["node.settings.update"], "settings": {"keepAwake": {"mode": "MODE_OFF"}}, "settingsVersion": "v1",
            "awake": {"holding": false, "mode": "MODE_OFF"}})));
        next_device::stand_in::core(move |method, path, body| {
            let route = path.split('?').next().unwrap();
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1") => (200, json!({"workspace": {"id": "ws_1", "role": "ROLE_OWNER", "traceDays": 90}})),
                ("GET", r) if r.ends_with("/nodes") => (200, json!({"nodes": [node.lock().unwrap().clone()]})),
                ("GET", _) => (200, json!({})),
                (_, r) if r.contains("node-settings") => {
                    std::thread::sleep(Duration::from_millis(150));
                    match answer.lock().unwrap().clone() {
                        Answer::Refuse(s, w) => (s, json!({"error": {"code": "invalid_request", "message": w}})),
                        Answer::Queue => (200, json!({"job": {"id": "job_9", "state": "STATE_QUEUED"}, "node": node.lock().unwrap().clone()})),
                        Answer::Write => {
                            let mut n = node.lock().unwrap();
                            let keep = body["settings"]["keepAwake"].as_object().cloned().unwrap_or_default();
                            let mask = body["updateMask"].as_str().unwrap_or_default().trim_start_matches("keepAwake.").to_string();
                            match keep.get(&mask) {
                                Some(v) => n["settings"]["keepAwake"][&mask] = v.clone(),
                                None => {
                                    n["settings"]["keepAwake"].as_object_mut().unwrap().remove(&mask);
                                }
                            }
                            let v: u32 = n["settingsVersion"].as_str().unwrap().trim_start_matches('v').parse().unwrap();
                            n["settingsVersion"] = json!(format!("v{}", v + 1));
                            (200, json!({"job": {"id": "job_9", "state": "STATE_DONE"}, "node": n.clone()}))
                        }
                    }
                }
                _ => (200, json!({})),
            }
        })
    }

    fn changes(seen: &next_device::stand_in::Seen) -> Vec<(String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m != "GET" && p.contains("node-settings")).map(|(_, p, b)| {
            let mut b = b.clone();
            if let Some(o) = b.as_object_mut() {
                o.remove("workspace");
            }
            (p.clone(), b)
        }).collect()
    }

    fn board() -> (LiveBoard, next_device::stand_in::Seen, Arc<Mutex<Answer>>) {
        let answer = Arc::new(Mutex::new(Answer::Write));
        let (url, seen) = core(answer.clone());
        let b = LiveBoard::open(&url, "tok");
        until("the nodes", || b.loaded() && !b.nodes().is_empty() && b.owner_of_workspace().is_some());
        (b, seen, answer)
    }

    fn mode(b: &LiveBoard) -> Mode {
        shown_mode(&settings(settings_node(&b.nodes(), "air").unwrap()))
    }

    #[test]
    fn a_mode_shows_at_once_goes_with_the_version_read_and_the_next_at_the_answers() {
        let (mut b, seen, _) = board();
        assert_eq!(b.owner_of_workspace(), Some(true));
        b.keep_awake("air", Edit::Mode(Mode::MODE_WORKING)).unwrap();
        assert_eq!(mode(&b), Mode::MODE_WORKING, "at once");
        assert_eq!(b.awake_phase("air"), Phase::Saving("keep_awake.mode".into()));
        // a second before core answers the first: sent at the version the first's answer brings
        b.keep_awake("air", Edit::Mode(Mode::MODE_SCHEDULE)).unwrap();
        until("both answers", || changes(&seen).len() == 2 && b.awake_phase("air") == Phase::Idle);
        let c = changes(&seen);
        assert!(c[0].0.ends_with("/node-settings/machine_16530"), "{}", c[0].0);
        assert_eq!(c[0].1, json!({"machine": {"id": "machine_16530"}, "settings": {"keepAwake": {"mode": "MODE_WORKING"}},
            "updateMask": "keepAwake.mode", "version": "v1"}));
        assert_eq!(c[1].1["version"], json!("v2"), "the first's answer moved it on");
        assert_eq!(mode(&b), Mode::MODE_SCHEDULE, "the second stays");
        assert_eq!(settings_node(&b.nodes(), "air").unwrap().settings_version.as_deref(), Some("v3"));
        // a session ended: the mask names it, the settings leave it out
        b.keep_awake("air", Edit::Session(None)).unwrap();
        until("the third", || changes(&seen).len() == 3);
        assert_eq!(changes(&seen)[2].1["settings"], json!({"keepAwake": {}}));
        assert_eq!(changes(&seen)[2].1["updateMask"], json!("keepAwake.session"));
        assert!(b.take_refused().is_empty(), "never a line: the page says it");
    }

    #[test]
    fn a_refusal_puts_its_field_back_and_says_why_on_the_page() {
        let (mut b, _seen, answer) = board();
        *answer.lock().unwrap() = Answer::Refuse(422, "stop_below_percent must be at most 100");
        b.keep_awake("air", Edit::StopBelow(30)).unwrap();
        assert_eq!(settings(settings_node(&b.nodes(), "air").unwrap()).stop_below_percent, Some(30), "at once");
        until("the refusal", || b.awake_phase("air") != Phase::Saving("keep_awake.stop_below_percent".into()));
        assert_eq!(b.awake_phase("air"), Phase::Failed {
            path: "keep_awake.stop_below_percent".into(),
            message: "stop_below_percent must be at most 100".into()
        });
        assert_eq!(settings(settings_node(&b.nodes(), "air").unwrap()).stop_below_percent, None, "put back");
        *answer.lock().unwrap() = Answer::Refuse(422, "node.toml doesn't read, so nothing was changed: line 2: bad key");
        b.keep_awake("air", Edit::Display(true)).unwrap();
        until("the second refusal", || matches!(b.awake_phase("air"), Phase::Unreadable(_)));
        assert_eq!(b.awake_phase("air"), Phase::Unreadable("line 2: bad key".into()));
        *answer.lock().unwrap() = Answer::Refuse(409, "the file changed since v1");
        b.keep_awake("air", Edit::Mode(Mode::MODE_ALWAYS)).unwrap();
        until("the conflict", || b.awake_phase("air") == Phase::Conflict);
        assert_eq!(mode(&b), Mode::MODE_OFF, "what it has: the change wasn't saved");
    }

    #[test]
    fn a_change_its_node_hasnt_taken_yet_waits_shown_until_a_new_version() {
        let (mut b, _seen, answer) = board();
        *answer.lock().unwrap() = Answer::Queue;
        let sleep = Session { awake: false, until: Some(1_762_560_000), by: Some("james".into()) };
        b.keep_awake("air", Edit::Session(Some(sleep.clone()))).unwrap();
        until("queued", || b.awake_phase("air") == Phase::Queued);
        b.refresh();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(awake::session(&settings(settings_node(&b.nodes(), "air").unwrap())), Some(sleep), "core's older copy doesn't hide it");
        assert_eq!(b.awake_phase("air"), Phase::Queued);
    }

    // ---- VEL-105 step 5a, dd-awake: schedule mode's times

    fn times(b: &LiveBoard) -> Vec<awake::Window> {
        awake::windows(&settings(settings_node(&b.nodes(), "air").unwrap()))
    }

    #[test]
    fn the_times_go_whole_with_the_version_read_and_the_last_removed_takes_them_off() {
        let (mut b, seen, _) = board();
        let late = awake::Window { days: vec![6, 7], from: "22:00".into(), to: "02:00".into() };
        b.keep_awake("air", Edit::Windows(vec![awake::Window::default(), late.clone()])).unwrap();
        assert_eq!(times(&b).len(), 2, "at once");
        until("the answer", || changes(&seen).len() == 1 && b.awake_phase("air") == Phase::Idle);
        assert_eq!(changes(&seen)[0].1, json!({"machine": {"id": "machine_16530"}, "settings": {"keepAwake": {"windows": [
            {"days": ["WEEKDAY_MON", "WEEKDAY_TUE", "WEEKDAY_WED", "WEEKDAY_THU", "WEEKDAY_FRI"], "from": "08:00", "to": "23:00"},
            {"days": ["WEEKDAY_SAT", "WEEKDAY_SUN"], "from": "22:00", "to": "02:00"},
        ]}}, "updateMask": "keepAwake.windows", "version": "v1"}));
        assert_eq!(times(&b), [awake::Window::default(), late], "as core wrote it");
        b.keep_awake("air", Edit::Windows(vec![])).unwrap();
        until("the second", || changes(&seen).len() == 2 && b.awake_phase("air") == Phase::Idle);
        let c = changes(&seen);
        assert_eq!((&c[1].1["settings"], &c[1].1["updateMask"], &c[1].1["version"]), (&json!({"keepAwake": {}}), &json!("keepAwake.windows"), &json!("v2")));
        assert!(times(&b).is_empty());
    }
}
