//! Task writes on core (VEL-46), as the Swift app sends them (ios/MessageBoard/Support/Projects.swift's `move`, `undo`
//! and `replan`; BoardV1+Projects.swift): a move is `TransitionTask {task, to}` (a column's move names its category, as
//! Swift's ProjectColumn does), Undo is `UndoMove {move}` with the move core answered it with, and a plan's end is
//! `UpdateTask {task, changes: {work: {start|target}}, update_mask: "work.start"|"work.target", revision}` (an epic's,
//! `UpdateEpic {epic, …}` the same; the live board lists a project's epics with ListEpics, closed ones too). Each shows
//! here at once, then goes on the writer (writes.rs), in order. One core turns down is put back, unless that field has
//! been changed again since, and its line waits for the app ("Couldn't move VEL-40: …"; a stale revision's 409 in
//! Swift's words, `CHANGED_SINCE`). Core's answer brings its copy of the field and the task's revision: a write made
//! meanwhile goes at that revision, as it's sent.

use std::sync::Arc;

use next_board::task_writes::{self, CHANGED_SINCE, PlanEnd, Ymd};
use next_board::{Epic, STATES, Task};
use serde::Serialize;
use serde::de::DeserializeOwned;
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Job, send, words};
use crate::{Shared, State};

/// The task, by id or ref, among those loaded.
fn find<'a>(st: &'a mut State, task: &str) -> Option<&'a mut Task> {
    st.tasks.values_mut().flatten().find(|t| t.id == task || t.r#ref == task)
}

/// A field of a task's or an epic's work in the API's JSON (`state`, `start`, `revision`…).
fn field<T: Serialize>(t: &T, name: &str) -> Option<Value> {
    serde_json::to_value(t).ok()?.pointer(&format!("/work/{name}")).cloned()
}

/// The task or epic with these fields of its work set (None: cleared).
fn set<T: Serialize + DeserializeOwned>(t: &mut T, fields: &[(&str, Option<Value>)]) {
    let Ok(mut v) = serde_json::to_value(&*t) else { return };
    let Some(obj) = v.as_object_mut() else { return };
    let work = obj.entry("work").or_insert_with(|| json!({}));
    let Some(w) = work.as_object_mut() else { return };
    for (k, val) in fields {
        match val {
            Some(x) => w.insert(k.to_string(), x.clone()),
            None => w.remove(*k),
        };
    }
    if let Ok(new) = serde_json::from_value(v) {
        *t = new;
    }
}

/// What a move changes, as these fields.
const MOVED: [&str; 3] = ["state", "startedAt", "closedAt"];

fn fields_of(t: &Task, names: &[&'static str]) -> Vec<(&'static str, Option<Value>)> {
    names.iter().map(|n| (*n, field(t, n))).collect()
}

/// A column's category as a move names it ("active"), else the state's own name.
fn to_word(state: &str) -> String {
    STATES
        .iter()
        .find(|(n, _)| *n == state)
        .map(|(_, c)| c.trim_start_matches("CATEGORY_").to_ascii_lowercase())
        .unwrap_or_else(|| state.to_string())
}

/// The loaded task or epic with this id: a field of its work (Some(None): unset); None, not loaded.
fn item_field(st: &State, id: &str, name: &str) -> Option<Option<Value>> {
    if let Some(t) = st.tasks.values().flatten().find(|t| t.id == id) {
        return Some(field(t, name));
    }
    st.epics.values().flatten().find(|e| e.id == id).map(|e| field(e, name))
}

/// The loaded task or epic with this id, these fields of its work set.
fn item_set(st: &mut State, id: &str, fields: &[(&str, Option<Value>)]) {
    if let Some(t) = st.tasks.values_mut().flatten().find(|t| t.id == id) {
        return set(t, fields);
    }
    if let Some(e) = st.epics.values_mut().flatten().find(|e| e.id == id) {
        set(e, fields);
    }
}

/// Whether the item's fields are still as the write left them.
fn still(st: &State, id: &str, made: &[(&'static str, Option<Value>)]) -> bool {
    made.iter().all(|(k, val)| item_field(st, id, k).is_some_and(|now| now == *val))
}

/// The task (or epic) core answered with: its revision always; the write's fields too when they're still as the
/// write left them (`made`), so a change made meanwhile stays shown.
fn took(st: &mut State, id: &str, made: &[(&'static str, Option<Value>)], v: &Value) {
    let Some(core) = v.get("task").or_else(|| v.get("epic")) else { return };
    let of = |k: &str| core.pointer(&format!("/work/{k}")).cloned();
    let mut now: Vec<(&str, Option<Value>)> = vec![("revision", of("revision"))];
    if still(st, id, made) {
        now.extend(made.iter().map(|(k, _)| (*k, of(k))));
    }
    item_set(st, id, &now);
}

/// Puts the fields back as they were, if they're still as the write left them; whether it did.
fn put_back(st: &mut State, id: &str, was: &[(&'static str, Option<Value>)], made: &[(&'static str, Option<Value>)]) -> bool {
    if !still(st, id, made) {
        return false;
    }
    item_set(st, id, was);
    true
}

/// A move (or, `undo`, a move taken back) to a state by name: shown at once, core told after.
pub(crate) fn move_task(shared: &Arc<Shared>, client: &Client, task: &str, state: &str, undo: bool) -> Option<Task> {
    let (_, category) = STATES.iter().find(|(n, _)| *n == state)?;
    let (id, r, was, made, shown, move_id) = {
        let mut st = shared.state.lock().unwrap();
        let t = find(&mut st, task)?;
        let before = t.clone();
        let after = task_writes::moved(&before, state, category, &next_board::iso(next_board::unix_now()))?;
        let (was, made) = (fields_of(&before, &MOVED), fields_of(&after, &MOVED));
        set(t, &made);
        let shown = t.clone();
        let (id, r) = (before.id.clone(), before.r#ref.clone());
        let move_id = if undo { st.moves.get(&id).cloned() } else { None };
        (id, r, was, made, shown, move_id)
    };
    shared.changed();
    let (id1, id2, id3) = (id.clone(), id.clone(), id.clone());
    let made2 = made.clone();
    let to = to_word(state);
    let line = if undo { format!("Couldn't undo {r}'s move") } else { format!("Couldn't move {r}") };
    let req = json!({"task": {"id": id}, "to": to});
    // Undo names the move core answered the move with: known by the time it's sent, as the writer takes them in order
    let late: Option<crate::writes::Late> = undo.then(|| {
        let known = move_id;
        Box::new(move |st: &State| {
            Some(match known.or_else(|| st.moves.get(&id3).cloned()) {
                Some(m) => ("UndoMove", json!({"move": {"id": m}})),
                None => ("TransitionTask", json!({"task": {"id": id3}, "to": to})),
            })
        }) as crate::writes::Late
    });
    send(shared, client, Job {
        method: "TransitionTask",
        req,
        late,
        back: Box::new(move |st, e| put_back(st, &id1, &was, &made).then(|| format!("{line}: {}", words(e)))),
        took: Box::new(move |st, v| {
            if undo {
                st.moves.remove(&id2);
            } else if let Some(m) = v.pointer("/move/id").and_then(|m| m.as_str()) {
                st.moves.insert(id2.clone(), m.to_string());
            }
            took(st, &id2, &made2, &v);
        }),
    });
    Some(shown)
}

/// One end of a task's or an epic's plan to a day: shown at once, core told after at the revision the cache has as
/// it's sent.
pub(crate) fn replan(shared: &Arc<Shared>, client: &Client, item: &str, end: PlanEnd, day: Option<Ymd>) -> Result<(), String> {
    let f = end.field();
    let want = day.map(task_writes::date_json);
    let (epic, id, r, was) = {
        let st = shared.state.lock().unwrap();
        let found = st.tasks.values().flatten().find(|t| t.id == item || t.r#ref == item).map(|t| (false, t.id.clone(), t.r#ref.clone(), field(t, f)));
        let found = found.or_else(|| {
            st.epics.values().flatten().find(|e| e.id == item || e.r#ref == item).map(|e| (true, e.id.clone(), e.r#ref.clone(), field(e, f)))
        });
        let Some(found) = found else { return Err(next_board::writes::CANT.into()) };
        found
    };
    if was == want {
        return Ok(());
    }
    let (was, made) = (vec![(f, was)], vec![(f, want)]);
    item_set(&mut shared.state.lock().unwrap(), &id, &made);
    shared.changed();
    let (id1, id2, id3) = (id.clone(), id.clone(), id.clone());
    let made2 = made.clone();
    let line = task_writes::replan_line(&r, end);
    let work = match day {
        Some(d) => json!({f: task_writes::date_json(d)}),
        None => json!({}),
    };
    let late: crate::writes::Late = Box::new(move |st: &State| {
        let (method, key) = if epic { ("UpdateEpic", "epic") } else { ("UpdateTask", "task") };
        let mut req = json!({key: {"id": id3}, "changes": {"work": work}, "updateMask": format!("work.{f}")});
        // Core's revisions start at 1, so 0 would always be stale: with none loaded the write goes without one, which
        // core takes as "whatever it's at" (the mask still keeps it to this one end).
        if let Some(rev) = item_field(st, &id3, "revision").flatten().and_then(|r| r.as_i64()).filter(|r| *r > 0) {
            req["revision"] = json!(rev);
        }
        Some((method, req))
    });
    send(shared, client, Job {
        method: "UpdateTask",
        req: Value::Null,
        late: Some(late),
        back: Box::new(move |st, e| {
            let why = if e.starts_with("core: 409") { CHANGED_SINCE.to_string() } else { words(e) };
            put_back(st, &id1, &was, &made).then(|| format!("{line}: {why}"))
        }),
        took: Box::new(move |st, v| took(st, &id2, &made2, &v)),
    });
    Ok(())
}

/// A project's epics, closed ones too (ListEpics).
pub(crate) fn epics_of(shared: &Shared, client: &Client, project: &str) -> Result<(), String> {
    let got: next_board::pb::ListEpicsResponse =
        crate::call(client, "ListEpics", json!({"project": crate::reference(project, "project_"), "closed": true, "page": {"limit": 200}}))?;
    let epics: Vec<Epic> = got.epics;
    shared.state.lock().unwrap().epics.insert(project.to_string(), epics);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use next_board::{Board, PlanEnd, Task};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// What the stand-in core does with the next write: take it, turn it down (422), or say it's stale (409).
    #[derive(Clone, Copy, PartialEq)]
    enum Answer {
        Take,
        Refuse,
        Stale,
    }

    /// A stand-in core with one project and one task (VEL-40, Todo, target 13 Nov, revision 4); each write is answered
    /// as `answer` says, a moment later, with the task as core then has it.
    fn core(answer: Arc<Mutex<Answer>>) -> (String, next_device::stand_in::Seen) {
        core_at(answer, 4)
    }

    /// The stand-in core with the task at revision `first` (0: listed without one, as the API's JSON leaves out a 0).
    fn core_at(answer: Arc<Mutex<Answer>>, first: u32) -> (String, next_device::stand_in::Seen) {
        let rev = Arc::new(AtomicU32::new(first.max(4)));
        let task = move |rev: u32, state: &str, cat: &str, target: Value| {
            let mut t = json!({"id": "task_40", "ref": "VEL-40", "project": {"id": "project_1", "name": "VEL"},
                "work": {"title": "Ship it", "kind": "task", "state": {"kind": "task", "name": state, "category": cat},
                         "target": target, "revision": rev}});
            if rev == 0 {
                t["work"].as_object_mut().unwrap().remove("revision");
            }
            t
        };
        next_device::stand_in::core(move |method, path, body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let target = json!({"year": 2026, "month": 11, "day": 13});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/projects") => (200, json!({"projects": [{"id": "project_1", "key": "VEL"}]})),
                ("GET", "/v1/workspaces/ws_1/tasks") => (200, json!({"tasks": [task(first, "Todo", "CATEGORY_TODO", target)]})),
                ("GET", "/v1/workspaces/ws_1/epics") => (200, json!({"epics": [{"id": "epic_2", "ref": "VEL-E2", "project": {"id": "project_1", "name": "VEL"},
                    "work": {"title": "Writes", "kind": "epic", "start": {"year": 2026, "month": 11, "day": 2}, "revision": 9}}]})),
                ("GET", _) => (200, json!({})),
                _ => {
                    std::thread::sleep(Duration::from_millis(150));
                    match *answer.lock().unwrap() {
                        Answer::Refuse => return (422, json!({"error": {"code": "invalid_request", "message": "not yours to change"}})),
                        Answer::Stale => return (409, json!({"error": {"code": "aborted", "message": "revision 4 is stale"}})),
                        Answer::Take => {}
                    }
                    let r = rev.fetch_add(1, Ordering::SeqCst) + 1;
                    if route.ends_with(":transition") {
                        let to = body.get("to").and_then(|t| t.as_str()).unwrap_or_default().to_string();
                        let (name, cat) = if to == "active" { ("In progress", "CATEGORY_ACTIVE") } else { ("Done", "CATEGORY_DONE") };
                        return (200, json!({"task": task(r, name, cat, target), "move": {"id": "move_7"}}));
                    }
                    if route.ends_with(":undo") {
                        return (200, json!({"move": {"id": "move_8"}}));
                    }
                    if route.contains("/epics/") {
                        let st = body.pointer("/changes/work/start").cloned().unwrap_or(Value::Null);
                        return (200, json!({"epic": {"id": "epic_2", "ref": "VEL-E2", "work": {"start": st, "revision": 10}}}));
                    }
                    let t = body.pointer("/changes/work/target").cloned().unwrap_or(Value::Null);
                    (200, json!({"task": task(r, "Todo", "CATEGORY_TODO", t)}))
                }
            }
        })
    }

    /// The writes core was sent, each body less the workspace the client adds.
    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        let mut w: Vec<(String, String, Value)> = seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect();
        for (_, _, body) in &mut w {
            if let Some(o) = body.as_object_mut() {
                o.remove("workspace");
            }
        }
        w
    }

    fn board() -> (LiveBoard, next_device::stand_in::Seen, Arc<Mutex<Answer>>) {
        board_at(4)
    }

    fn board_at(first: u32) -> (LiveBoard, next_device::stand_in::Seen, Arc<Mutex<Answer>>) {
        let answer = Arc::new(Mutex::new(Answer::Take));
        let (url, seen) = core_at(answer.clone(), first);
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.tasks("VEL");
        until("the project's tasks", || b.tasks("VEL").len() == 1);
        (b, seen, answer)
    }

    fn task(b: &LiveBoard) -> Task {
        b.tasks("VEL")[0].clone()
    }

    fn state(t: &Task) -> String {
        t.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.name.clone()).unwrap_or_default()
    }

    fn target(t: &Task) -> Option<(i32, i32, i32)> {
        t.work.as_option().and_then(|w| w.target.as_option()).map(|d| (d.year, d.month, d.day))
    }

    fn revision(t: &Task) -> i32 {
        t.work.as_option().map(|w| w.revision).unwrap_or_default()
    }

    #[test]
    fn a_move_shows_at_once_goes_as_transition_task_naming_the_column_and_undo_is_undo_move() {
        let (mut b, seen, _) = board();
        let t = b.move_task("VEL-40", "In progress").expect("a task and a state here");
        assert_eq!(state(&t), "In progress");
        assert_eq!(state(&task(&b)), "In progress", "at once, before core's answer");
        until("core's answer", || revision(&task(&b)) == 5);
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("POST", "/v1/workspaces/ws_1/tasks/task_40:transition"));
        assert_eq!(w[0].2, json!({"task": {"id": "task_40"}, "to": "active"}), "Swift's fields: the column's category");
        // Undo: the move core answered with, taken back
        b.undo_move("VEL-40", "Todo").unwrap();
        assert_eq!(state(&task(&b)), "Todo", "at once");
        until("the undo", || writes(&seen).len() == 2);
        let w = writes(&seen);
        assert_eq!((w[1].1.as_str(), &w[1].2), ("/v1/workspaces/ws_1/moves/move_7:undo", &json!({"move": {"id": "move_7"}})));
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_move_core_turns_down_goes_back_with_cores_words() {
        let (mut b, _seen, answer) = board();
        *answer.lock().unwrap() = Answer::Refuse;
        b.move_task("VEL-40", "Done").unwrap();
        assert_eq!(state(&task(&b)), "Done", "shown at once");
        until("the refusal", || state(&task(&b)) == "Todo");
        assert_eq!(b.take_refused(), ["Couldn't move VEL-40: not yours to change"]);
        assert!(b.take_refused().is_empty(), "said once");
        assert!(b.move_task("VEL-40", "Nowhere").is_none(), "no such state");
        assert!(b.move_task("VEL-99", "Done").is_none(), "no such task");
    }

    #[test]
    fn a_replan_goes_as_update_task_with_its_mask_and_revision_and_the_next_at_cores_new_revision() {
        let (mut b, seen, _) = board();
        b.replan("VEL-40", PlanEnd::Target, Some((2026, 11, 15))).unwrap();
        assert_eq!(target(&task(&b)), Some((2026, 11, 15)), "at once");
        // a second before core answers the first: sent at the revision the first's answer brings
        b.replan("VEL-40", PlanEnd::Target, Some((2026, 11, 16))).unwrap();
        until("both answers", || writes(&seen).len() == 2 && revision(&task(&b)) == 6);
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("PATCH", "/v1/workspaces/ws_1/tasks/task_40"));
        assert_eq!(w[0].2, json!({"task": {"id": "task_40"}, "changes": {"work": {"target": {"year": 2026, "month": 11, "day": 15}}},
            "updateMask": "work.target", "revision": 4}));
        assert_eq!(w[1].2["revision"], json!(5), "the first's answer moved it on");
        assert_eq!(target(&task(&b)), Some((2026, 11, 16)), "the second's day stays");
        // cleared: the field named in the mask and left out
        b.replan("VEL-40", PlanEnd::Target, None).unwrap();
        until("the clear", || writes(&seen).len() == 3);
        assert_eq!(writes(&seen)[2].2, json!({"task": {"id": "task_40"}, "changes": {"work": {}}, "updateMask": "work.target", "revision": 6}));
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_replan_of_a_task_with_no_revision_loaded_goes_without_one() {
        let (mut b, seen, _) = board_at(0);
        assert_eq!(revision(&task(&b)), 0, "listed without one");
        b.replan("VEL-40", PlanEnd::Target, Some((2026, 11, 15))).unwrap();
        until("core's answer", || revision(&task(&b)) == 5);
        assert_eq!(writes(&seen)[0].2, json!({"task": {"id": "task_40"}, "changes": {"work": {"target": {"year": 2026, "month": 11, "day": 15}}},
            "updateMask": "work.target"}), "no revision: core's start at 1, so 0 would always be stale");
        b.replan("VEL-40", PlanEnd::Target, Some((2026, 11, 16))).unwrap();
        until("the second", || writes(&seen).len() == 2);
        assert_eq!(writes(&seen)[1].2["revision"], json!(5), "once core's answer brings one, at it");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_projects_epics_load_closed_ones_too_and_an_epics_end_goes_as_update_epic() {
        let (mut b, seen, _) = board();
        assert!(b.epics("VEL").is_empty(), "asked for, not here yet");
        until("the project's epics", || b.epics("VEL").len() == 1);
        let asked = seen.lock().unwrap().iter().find(|(m, p, _)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/epics")).cloned().unwrap();
        assert!(asked.1.contains("closed=true"), "closed ones too: {asked:?}");
        b.replan("VEL-E2", PlanEnd::Start, Some((2026, 11, 4))).unwrap();
        let start = |b: &LiveBoard| b.epics("VEL")[0].work.as_option().and_then(|w| w.start.as_option()).map(|d| (d.year, d.month, d.day));
        assert_eq!(start(&b), Some((2026, 11, 4)), "at once");
        until("core's answer", || b.epics("VEL")[0].work.as_option().map(|w| w.revision) == Some(10));
        let w = writes(&seen);
        assert_eq!((w[0].0.as_str(), w[0].1.as_str()), ("PATCH", "/v1/workspaces/ws_1/epics/epic_2"));
        assert_eq!(w[0].2, json!({"epic": {"id": "epic_2"}, "changes": {"work": {"start": {"year": 2026, "month": 11, "day": 4}}},
            "updateMask": "work.start", "revision": 9}));
        assert_eq!(start(&b), Some((2026, 11, 4)), "core's copy, the same day");
    }

    #[test]
    fn a_stale_replan_goes_back_in_swifts_words() {
        let (mut b, _seen, answer) = board();
        *answer.lock().unwrap() = Answer::Stale;
        b.replan("VEL-40", PlanEnd::Target, Some((2026, 11, 20))).unwrap();
        until("the refusal", || target(&task(&b)) == Some((2026, 11, 13)));
        assert_eq!(b.take_refused(), ["Couldn't move VEL-40's target: Someone changed it just now. Try again."]);
        assert_eq!(b.replan("VEL-99", PlanEnd::Start, None), Err(next_board::writes::CANT.into()), "not loaded here");
    }
}
