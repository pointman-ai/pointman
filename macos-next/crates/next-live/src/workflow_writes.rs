//! Workflows on core (VEL-46): the list (ListWorkflows, when first asked for) and a workflow's newest revision
//! (GetWorkflow), and the writes as Swift's list makes them (ios/MessageBoard/Workflows/WorkflowsList.swift,
//! Support/WorkflowEditor.swift). On or off: GetWorkflow for the file and its revision, then `SaveWorkflow {workflow,
//! text, revision}` with its `on` line set (`WorkflowFile.setting`), as a person's save. A dry run: `TestWorkflow
//! {workflow}`, or `{workflow, text}` with the file as switching would save it. Delete: `DeleteWorkflow {workflow}`.
//!
//! On, off and Delete show at once and go on the writer in turn; one core turns down is put back, unless it's been
//! changed again since, and its line waits in `take_refused` ("Couldn't switch canary off: …", "Couldn't delete
//! canary: …", core's whole words). A dry run's answer waits by its ticket. Core sends no event when a workflow
//! changes, so the list is core's as last read, with the writes' answers in it.
//!
//! The editor's (Swift's WorkflowEditor): a kept revision's file (`GetWorkflow {workflow, revision}`, read once: a
//! revision doesn't change), a dry run of the file as typed (`TestWorkflow {workflow, text}`), a person's save
//! (`SaveWorkflow {workflow, text, revision}`, 0 for a new one) and a draft turned down (`RejectWorkflow {workflow,
//! revision}`). A save or a rejection isn't shown before core answers, as Swift's editor waits: it goes on the writer
//! in its turn, and its answer waits by its ticket (core's workflow, or what core sent refusing it), with core's
//! workflow in the list after and the file read again.
//!
//! A refused save, rejection or dry run keeps what core sent (Swift's `WorkflowCalls.refused`): its status and words, a
//! 422's problems and a 409's revision, read from the client's error before it's made words (these writes only).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::locks::Mutex;

use next_board::pb::{GetWorkflowLayoutResponse, GetWorkflowResponse, GetWorkflowSchemaResponse, ListWorkflowEventsResponse, ListWorkflowsResponse, Workflow, WorkflowEvent, WorkflowLayout, WorkflowSchema};
use next_board::ListLoad;
use next_board::workflow_writes::{self, DELETE_REFUSED, DryRun, Refused, SWITCH_REFUSED, title_of};
use pointman_client::{Client, Error};
use serde_json::{Value, json};

use crate::awake::{message, status};
use crate::writes::{Job, Work, send, send_work};
use crate::{Shared, State, Want, call};

/// The workflows as core has them, with the writes made here.
#[derive(Default)]
pub(crate) struct FlowsState {
    /// None until it's been read
    pub(crate) list: Option<Vec<Workflow>>,
    /// how its last read went; None: not read yet
    pub(crate) load: Option<ListLoad>,
    /// what core wouldn't give, or wasn't there to: not asked for again until it's told to (`again`). A failure moves the
    /// board's version, and a view reads what it shows again as that moves: asked for at every read, it would go round
    pub(crate) failed: BTreeSet<Want>,
    pub(crate) details: HashMap<String, GetWorkflowResponse>,
    /// dry runs' answers, by ticket (from 1): None while on their way
    pub(crate) tests: Vec<Option<Result<DryRun, Refused>>>,
    /// kept revisions' files, by (name, revision), once read: None, core has no such revision
    pub(crate) revisions: HashMap<(String, i32), Option<GetWorkflowResponse>>,
    /// saves' and rejections' answers, by ticket (from 1): None while on their way
    pub(crate) saves: Vec<Option<Result<Workflow, Refused>>>,
    /// what a workflow can say, as core's editor data (GetWorkflowSchema), once read
    pub(crate) schema: Option<WorkflowSchema>,
    /// what each workflow's trigger saw lately (ListWorkflowEvents), once read
    pub(crate) events: HashMap<String, Vec<WorkflowEvent>>,
    /// where each workflow's nodes sit on the canvas (GetWorkflowLayout), read with its file; none, or core couldn't
    /// say: the app lays them out
    pub(crate) layouts: HashMap<String, WorkflowLayout>,
}

/// What core sent refusing a save, a rejection or a dry run, as Swift's `WorkflowCalls.refused` reads it: its status,
/// its words (an answer that isn't /v1's error, Swift's "Core answered 500."), a 422's `problems` and a 409's
/// `revision`. Not core's answer (it couldn't be reached): the words alone, status 0.
pub(crate) fn refused_of(e: &Error) -> Refused {
    match e {
        Error::Status { status, code, message, more } => Refused {
            status: *status,
            message: match (code.is_empty(), *status) {
                (false, _) => message.clone(),
                (true, 404) => "That workflow isn't there.".into(),
                (true, s) => format!("Core answered {s}."),
            },
            problems: serde_json::from_value(more["problems"].clone()).unwrap_or_default(),
            revision: more["revision"].as_i64().and_then(|r| i32::try_from(r).ok()),
        },
        e => Refused::from(message(&e.to_string())),
    }
}

/// Where a call's refusal is kept, as core sent it, for its `back` (which has only its words).
type Kept = Arc<Mutex<Option<Refused>>>;

/// A call whose refusal is kept whole in `kept`, besides its words.
fn kept_call(c: &Client, method: &str, req: Value, kept: &Kept) -> Result<Value, String> {
    futures::executor::block_on(c.call::<Value, Value>(method, &req)).map_err(|e| {
        *kept.lock().unwrap() = Some(refused_of(&e));
        e.to_string()
    })
}

/// The refusal kept for `back`; none (a call before it failed, as a file read): its words.
fn kept_or(kept: &Kept, e: &str) -> Refused {
    kept.lock().unwrap().take().unwrap_or_else(|| Refused::from(message(e)))
}

fn flow(name: &str) -> Value {
    json!({"name": name})
}

/// The workspace's workflows (ListWorkflows), not archived ones.
pub(crate) fn workflows_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got = crate::call_as::<ListWorkflowsResponse>(client, "ListWorkflows", json!({}));
    let mut st = shared.state.lock().unwrap();
    match got {
        Ok(got) => {
            st.flows.list = Some(got.workflows);
            st.flows.load = Some(ListLoad::Loaded);
            Ok(())
        }
        Err(e) => {
            st.flows.load = Some(crate::failed(&e));
            Err(e.to_string())
        }
    }
}

/// One of the workflows' reads, as it went: one that failed is kept (`FlowsState::failed`).
pub(crate) fn kept(shared: &Shared, want: &Want, got: Result<(), String>) -> Result<(), String> {
    let mut st = shared.state.lock().unwrap();
    if got.is_ok() {
        st.flows.failed.remove(want);
    } else {
        st.flows.failed.insert(want.clone());
    }
    got
}

/// A read of the workflows a view asked for, unless core wouldn't give it last time.
pub(crate) fn ask(shared: &Shared, want: Want) {
    if !shared.state.lock().unwrap().flows.failed.contains(&want) {
        shared.want_once(want);
    }
}

/// The list again, and what failed of the rest (Try Again, Reload, and a full load once they've been asked for).
pub(crate) fn again(shared: &Shared) {
    let failed = {
        let mut st = shared.state.lock().unwrap();
        if st.flows.list.is_none() {
            st.flows.load = None; // coming, not failed, till core answers
        }
        std::mem::take(&mut st.flows.failed)
    };
    for want in failed.into_iter().chain([Want::Workflows]) {
        shared.want_once(want);
    }
}

/// What a workflow can say (GetWorkflowSchema): each trigger's and step's fields and what they give, the board's events
/// and the graph's node kinds, for the editor's step cards and pickers and the graph. Read once, as Swift's editor does.
pub(crate) fn schema_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: GetWorkflowSchemaResponse = call(client, "GetWorkflowSchema", json!({}))?;
    shared.state.lock().unwrap().flows.schema = Some(got.workflow_schema.into_option().unwrap_or_default());
    Ok(())
}

/// What a workflow's trigger saw lately, newest first, matched or not (ListWorkflowEvents: a week, the last 50), for
/// the editor's Filter, as Swift's editor reads them when it opens.
pub(crate) fn events_of(shared: &Shared, client: &Client, name: &str) -> Result<(), String> {
    let got: ListWorkflowEventsResponse = call(client, "ListWorkflowEvents", json!({"workflow": flow(name)}))?;
    shared.state.lock().unwrap().flows.events.insert(name.to_string(), got.events);
    Ok(())
}

/// A workflow's newest revision, its file and graph (GetWorkflow), and where its nodes sit (GetWorkflowLayout), read
/// with it as Swift's editor reads both (WorkflowEditor.swift: with no places the app lays the graph out), so the places
/// are there when the graph is. Core saying there are none takes them away; core not answering this time keeps the
/// ones read before, so a read again that fails once doesn't move every node.
pub(crate) fn workflow_of(shared: &Shared, client: &Client, name: &str) -> Result<(), String> {
    let got: GetWorkflowResponse = call(client, "GetWorkflow", json!({"workflow": flow(name)}))?;
    let layout = call::<GetWorkflowLayoutResponse>(client, "GetWorkflowLayout", json!({"workflow": flow(name)}));
    let mut state = shared.state.lock().unwrap();
    if let Ok(l) = layout {
        match l.layout.as_option().filter(|l| !l.nodes.is_empty()).cloned() {
            Some(l) => state.flows.layouts.insert(name.to_string(), l),
            None => state.flows.layouts.remove(name),
        };
    }
    state.flows.details.insert(name.to_string(), got);
    Ok(())
}

/// A kept revision of a workflow's file (GetWorkflow {workflow, revision}). One core hasn't (its 404) is kept as none,
/// so it isn't asked again.
pub(crate) fn revision_of(shared: &Shared, client: &Client, name: &str, revision: i32) -> Result<(), String> {
    let got = match call::<GetWorkflowResponse>(client, "GetWorkflow", json!({"workflow": flow(name), "revision": revision})) {
        Ok(got) => Some(got),
        Err(e) if status(&e) == 404 => None,
        Err(e) => return Err(e),
    };
    shared.state.lock().unwrap().flows.revisions.insert((name.to_string(), revision), got);
    Ok(())
}

/// The file as it's saved now and its revision (GetWorkflow, read as the write goes).
fn file(client: &Client, name: &str) -> Result<(String, i32), String> {
    let got: GetWorkflowResponse = call(client, "GetWorkflow", json!({"workflow": flow(name)}))?;
    let f = got.file.as_option().cloned().unwrap_or_default();
    Ok((f.text, f.revision))
}

fn on_of(st: &State, name: &str) -> Option<bool> {
    st.flows.list.as_ref()?.iter().find(|w| w.name == name).map(|w| w.on)
}

fn set_on(st: &mut State, name: &str, on: bool) {
    if let Some(w) = st.flows.list.as_mut().and_then(|l| l.iter_mut().find(|w| w.name == name)) {
        w.on = on;
    }
}

/// On or off, as you: shown at once, then the file saved with its `on` line set.
pub(crate) fn switch(shared: &Arc<Shared>, client: &Client, name: &str, on: bool) -> Result<(), String> {
    let title = {
        let mut st = shared.state.lock().unwrap();
        let Some(w) = st.flows.list.as_ref().and_then(|l| l.iter().find(|w| w.name == name)).cloned() else {
            return Err(format!("{name} isn't on the board"));
        };
        if w.on == on {
            return Ok(());
        }
        set_on(&mut st, name, on);
        title_of(&w)
    };
    shared.changed();
    let (n1, n2, n3) = (name.to_string(), name.to_string(), name.to_string());
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let (text, revision) = file(c, &n1)?;
            call(c, "SaveWorkflow", json!({"workflow": flow(&n1), "text": workflow_writes::setting(on, &text), "revision": revision}))
        }),
        back: Box::new(move |st, e| {
            if on_of(st, &n2) != Some(on) {
                return None;
            }
            set_on(st, &n2, !on);
            Some(format!("{SWITCH_REFUSED} {title} {}: {}", if on { "on" } else { "off" }, message(e)))
        }),
        took: Box::new(move |st, v| {
            // core's copy (its revision, who it's on as), unless it's been switched again since
            let Some(w) = v.get("workflow").cloned().and_then(|w| serde_json::from_value::<Workflow>(w).ok()) else { return };
            if on_of(st, &n3) == Some(on)
                && let Some(slot) = st.flows.list.as_mut().and_then(|l| l.iter_mut().find(|x| x.name == n3))
            {
                *slot = w;
            }
            st.flows.details.remove(&n3);
        }),
    });
    Ok(())
}

/// What a dry run tries.
pub(crate) enum Tried {
    /// the saved file
    Saved,
    /// the saved file as switching it on or off would save it
    Switched(bool),
    /// a file as typed in the editor, saved or not
    Typed(String),
}

/// A dry run: its ticket now, its answer by it later.
pub(crate) fn test(shared: &Arc<Shared>, client: &Client, name: &str, tried: Tried) -> u64 {
    let ticket = {
        let mut st = shared.state.lock().unwrap();
        st.flows.tests.push(None);
        st.flows.tests.len()
    };
    let n1 = name.to_string();
    let answer = move |st: &mut State, r: Result<DryRun, Refused>| {
        if let Some(slot) = st.flows.tests.get_mut(ticket - 1) {
            *slot = Some(r);
        }
    };
    let answer2 = answer;
    let kept = Kept::default();
    let k1 = kept.clone();
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let mut req = json!({"workflow": flow(&n1)});
            match tried {
                Tried::Saved => {}
                Tried::Switched(on) => {
                    let (text, _) = file(c, &n1)?;
                    req["text"] = json!(workflow_writes::setting(on, &text));
                }
                Tried::Typed(text) => req["text"] = json!(text),
            }
            kept_call(c, "TestWorkflow", req, &k1)
        }),
        back: Box::new(move |st, e| {
            answer(st, Err(kept_or(&kept, e)));
            None
        }),
        took: Box::new(move |st, v| answer2(st, Ok(workflow_writes::dry_run_of(&v)))),
    });
    ticket as u64
}

/// Deleted: out of the list at once, then DeleteWorkflow.
pub(crate) fn delete(shared: &Arc<Shared>, client: &Client, name: &str) -> Result<(), String> {
    let (at, was) = {
        let mut st = shared.state.lock().unwrap();
        let Some(list) = st.flows.list.as_mut() else { return Err(format!("{name} isn't on the board")) };
        let Some(at) = list.iter().position(|w| w.name == name) else { return Err(format!("{name} isn't on the board")) };
        (at, list.remove(at))
    };
    shared.changed();
    let title = title_of(&was);
    send(shared, client, Job {
        method: "DeleteWorkflow",
        req: json!({"workflow": flow(name)}),
        late: None,
        back: Box::new(move |st, e| {
            let list = st.flows.list.get_or_insert_with(Vec::new);
            if !list.iter().any(|w| w.name == was.name) {
                list.insert(at.min(list.len()), was);
            }
            Some(format!("{DELETE_REFUSED} {title}: {}", message(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// A person's save of the file as typed (`SaveWorkflow {workflow, text, revision}`; 0: only if it's new): its ticket.
pub(crate) fn save(shared: &Arc<Shared>, client: &Client, name: &str, text: &str, revision: i32) -> u64 {
    answered(shared, client, name, revision == 0, "SaveWorkflow", json!({"workflow": flow(name), "text": text, "revision": revision}))
}

/// An agent's draft turned down (`RejectWorkflow {workflow, revision}`): its ticket.
pub(crate) fn reject(shared: &Arc<Shared>, client: &Client, name: &str, revision: i32) -> u64 {
    answered(shared, client, name, false, "RejectWorkflow", json!({"workflow": flow(name), "revision": revision}))
}

/// A write the editor waits for: on the writer in its turn, nothing shown before core answers. Taken, core's workflow
/// replaces its row (a new one's added) and its files are dropped, to be read again; either way the answer waits by
/// the ticket, and no line goes to `take_refused` (the editor says it).
fn answered(shared: &Arc<Shared>, client: &Client, name: &str, new: bool, method: &'static str, req: Value) -> u64 {
    let ticket = {
        let mut st = shared.state.lock().unwrap();
        st.flows.saves.push(None);
        st.flows.saves.len()
    };
    let answer = move |st: &mut State, r: Result<Workflow, Refused>| {
        if let Some(slot) = st.flows.saves.get_mut(ticket - 1) {
            *slot = Some(r);
        }
    };
    let answer2 = answer;
    let n = name.to_string();
    let kept = Kept::default();
    let k1 = kept.clone();
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| kept_call(c, method, req, &k1)),
        back: Box::new(move |st, e| {
            answer(st, Err(kept_or(&kept, e)));
            None
        }),
        took: Box::new(move |st, v| {
            let w = v
                .get("workflow")
                .cloned()
                .and_then(|w| serde_json::from_value::<Workflow>(w).ok())
                .filter(|w| !w.name.is_empty())
                .unwrap_or_else(|| serde_json::from_value(json!({"name": n})).unwrap_or_default());
            if let Some(list) = st.flows.list.as_mut() {
                match list.iter_mut().find(|x| x.name == w.name) {
                    Some(slot) => *slot = w.clone(),
                    None if new => list.push(w.clone()),
                    None => {}
                }
            }
            // its newest file, and the kept ones (each with the row and the diff as they were), read again when asked
            st.flows.details.remove(&w.name);
            st.flows.revisions.retain(|(name, _), _| *name != w.name);
            answer2(st, Ok(w));
        }),
    });
    ticket as u64
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// A stand-in core with two workflows on (canary at revision 12, its file saying `on = true`; release-core): a
    /// save takes the `on` line it's sent, a dry run answers its steps, and a delete is refused unless `deletes`.
    fn core(deletes: bool) -> (String, next_device::stand_in::Seen) {
        core_failing(deletes, Default::default())
    }

    /// `core`, whose GetWorkflowLayout answers 503 while `fails` is set.
    fn core_failing(deletes: bool, fails: std::sync::Arc<std::sync::atomic::AtomicBool>) -> (String, next_device::stand_in::Seen) {
        core_like(deletes, fails, Default::default())
    }

    /// `core_failing`, whose ListWorkflows answers 403 while `refuses` is set.
    fn core_like(
        deletes: bool,
        fails: std::sync::Arc<std::sync::atomic::AtomicBool>,
        refuses: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> (String, next_device::stand_in::Seen) {
        let on = std::sync::Arc::new(Mutex::new(true));
        let text = |on: bool| format!("name = \"canary\"\ntitle = \"Canary fired\"\non = {on}\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nkind = \"post\"");
        next_device::stand_in::core(move |method, path, body| {
            let route = path.split('?').next().unwrap();
            let canary = |on: bool, rev: i32| json!({"id": "flow_1", "name": "canary", "title": "Canary fired", "on": on, "revision": rev});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/workflows") if refuses.load(std::sync::atomic::Ordering::SeqCst) => {
                    (403, json!({"error": {"code": "forbidden", "message": "You can't see this workspace's workflows"}}))
                }
                ("GET", "/v1/workspaces/ws_1/workflows") => (200, json!({"workflows": [canary(*on.lock().unwrap(), 12),
                    {"id": "flow_2", "name": "release-core", "title": "Release core", "on": true, "revision": 3}]})),
                ("GET", r) if r.ends_with("/workflows:get") && path.contains("workflow=canary") => {
                    let o = *on.lock().unwrap();
                    (200, json!({"workflow": canary(o, 12), "file": {"revision": 12, "text": text(o)}}))
                }
                (_, r) if r.contains(":test") || r.ends_with("/test") => {
                    std::thread::sleep(Duration::from_millis(100));
                    (200, json!({"event": {"token": "x"}, "steps": [{"step": "post", "kind": "WORKFLOW_STEP_KIND_POST", "would": "post \"fired\" in #ops"}]}))
                }
                (m, r) if m == "DELETE" || r.ends_with(":delete") => {
                    std::thread::sleep(Duration::from_millis(150));
                    if deletes { (200, json!({})) } else { (409, json!({"error": {"code": "conflict", "message": "canary isn't archived: archive it first"}})) }
                }
                // canary's places on the canvas (GetWorkflowLayout: its name where the route has its id)
                ("GET", r) if r.ends_with("/layout") && fails.load(std::sync::atomic::Ordering::SeqCst) => {
                    (503, json!({"error": {"code": "unavailable", "message": "core is restarting"}}))
                }
                ("GET", r) if r.ends_with("/workflows/canary/layout") => (200, json!({"layout": {"nodes": {"trigger": {"x": 40, "y": 80}}}})),
                ("GET", _) => (200, json!({})),
                (_, r) if r.ends_with(":save") => {
                    std::thread::sleep(Duration::from_millis(150));
                    let t = body["text"].as_str().unwrap_or_default();
                    let now = t.contains("on = true");
                    *on.lock().unwrap() = now;
                    (200, json!({"workflow": canary(now, 13), "saved": true}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn sent(seen: &next_device::stand_in::Seen, what: &str) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m != "GET" && p.contains(what)).cloned().collect()
    }

    fn board(deletes: bool) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core(deletes);
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert!(b.workflows().is_empty(), "asked for, not here yet");
        until("the workflows", || b.workflows().len() == 2);
        (b, seen)
    }

    fn on(b: &LiveBoard, name: &str) -> Option<bool> {
        b.workflows().iter().find(|w| w.name == name).map(|w| w.on)
    }

    /// VEL-191: a list core turns down is asked for once, however often a view reads it (each change of the board's, and a
    /// failure is one), and once more when it's told to (`reload_workflows`): it comes then. Before, every read asked again.
    #[test]
    fn a_list_core_turns_down_is_asked_for_again_only_when_told_to() {
        let refuses = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (url, seen) = core_like(true, Default::default(), refuses.clone());
        let mut b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert_eq!(b.workflows_load(), next_board::ListLoad::Loading, "not read yet");
        let asked = || seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.split('?').next().unwrap().ends_with("/workflows")).count();
        assert!(b.workflows().is_empty(), "asked for, not here yet");
        until("the refusal", || asked() == 1);
        for _ in 0..20 {
            assert!(b.workflows().is_empty());
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(asked(), 1, "read 20 times since, and asked for no more");
        assert_eq!(
            b.workflows_load(),
            next_board::ListLoad::Failed { why: "You can't see this workspace's workflows".into(), offline: false },
            "why, in core's words"
        );
        refuses.store(false, std::sync::atomic::Ordering::SeqCst);
        b.reload_workflows();
        until("the workflows", || b.workflows().len() == 2);
        assert_eq!((asked(), b.workflows_load()), (2, next_board::ListLoad::Loaded), "asked once more");
    }

    /// Where a workflow's nodes sit comes with its file, as Swift's editor reads both: canary's saved place, by its name
    /// in GetWorkflowLayout's route; release-core has none, so the app lays it out.
    #[test]
    fn a_workflows_saved_places_come_with_its_file() {
        let (b, seen) = board(true);
        assert!(b.workflow_layout("canary").is_none(), "not read yet");
        assert!(b.workflow("canary").is_none(), "asked for");
        until("canary's file", || b.workflow("canary").is_some());
        let l = b.workflow_layout("canary").expect("its places, read with its file");
        assert_eq!(l.nodes.get("trigger").map(|p| (p.x as f64, p.y as f64)), Some((40.0, 80.0)));
        let asked = seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains("/workflows/canary/layout")).count();
        assert_eq!(asked, 1, "GetWorkflowLayout once, with GetWorkflow");
        assert!(b.workflow("release-core").is_none());
        until("release-core's file", || b.workflow("release-core").is_some());
        assert!(b.workflow_layout("release-core").is_none(), "no places: the app lays it out");
    }

    /// A read again whose GetWorkflowLayout fails keeps the places read before, so the nodes don't jump to the app's
    /// own layout; core answering with none (release-core) takes them away.
    #[test]
    fn a_failed_layout_read_keeps_the_places_read_before() {
        let fails = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (url, _) = core_failing(true, fails.clone());
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert!(b.workflow("canary").is_none());
        until("canary's file", || b.workflow("canary").is_some());
        assert!(b.workflow_layout("canary").is_some());
        fails.store(true, std::sync::atomic::Ordering::SeqCst);
        super::workflow_of(&b.shared, &b.client, "canary").unwrap();
        let kept = b.workflow_layout("canary").expect("kept through the failed read");
        assert_eq!(kept.nodes.get("trigger").map(|p| (p.x as f64, p.y as f64)), Some((40.0, 80.0)));
        fails.store(false, std::sync::atomic::Ordering::SeqCst);
        super::workflow_of(&b.shared, &b.client, "release-core").unwrap();
        assert!(b.workflow_layout("release-core").is_none(), "core says none: none");
    }

    #[test]
    fn switching_off_saves_the_file_with_its_on_line_at_the_revision_read() {
        let (mut b, seen) = board(true);
        b.switch_workflow("canary", false).unwrap();
        assert_eq!(on(&b, "canary"), Some(false), "at once");
        until("the save", || !sent(&seen, ":save").is_empty() && b.workflows()[0].revision == 13);
        let s = sent(&seen, ":save");
        let mut body = s[0].2.clone();
        body.as_object_mut().unwrap().remove("workspace");
        assert_eq!(body["workflow"], json!({"name": "canary"}));
        assert_eq!(body["revision"], json!(12), "the revision read just before");
        assert!(body["text"].as_str().unwrap().contains("\non = false\n"), "{}", body["text"]);
        assert!(!body["text"].as_str().unwrap().contains("on = true"));
        assert_eq!(on(&b, "canary"), Some(false), "core's copy: still off");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_dry_run_of_the_file_as_switching_on_would_save_it_comes_by_its_ticket() {
        let (mut b, seen) = board(true);
        b.switch_workflow("canary", false).unwrap();
        until("off", || b.workflows()[0].revision == 13);
        let t = b.test_workflow("canary", Some(true)).unwrap();
        assert_eq!(b.tested(t), None, "on its way");
        until("the answer", || b.tested(t).is_some());
        let d = b.tested(t).unwrap().unwrap();
        assert_eq!((d.steps[0].kind.as_str(), d.steps[0].would.as_str()), ("post", "post \"fired\" in #ops"));
        let tests = sent(&seen, "test");
        assert!(tests[0].2["text"].as_str().unwrap().contains("on = true"), "the file as it would be saved");
        let plain = b.test_workflow("canary", None).unwrap();
        until("the second", || b.tested(plain).is_some());
        assert!(sent(&seen, "test")[1].2.get("text").is_none(), "Test: the saved file");
    }

    #[test]
    fn a_delete_core_turns_down_comes_back_in_its_place_with_cores_whole_words() {
        let (mut b, seen) = board(false);
        b.delete_workflow("canary").unwrap();
        assert_eq!(b.workflows().iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["release-core"], "gone at once");
        until("the refusal", || b.workflows().len() == 2);
        assert_eq!(b.workflows()[0].name, "canary", "back where it was");
        assert_eq!(b.take_refused(), ["Couldn't delete Canary fired: canary isn't archived: archive it first"]);
        let del = seen.lock().unwrap().iter().filter(|(m, p, _)| m == "DELETE" || p.contains(":delete")).cloned().collect::<Vec<_>>();
        assert_eq!(del.len(), 1, "DeleteWorkflow, once");
        assert!(del[0].1.contains("canary") || del[0].2["workflow"] == json!({"name": "canary"}), "{del:?}");
        // one core takes
        let (mut b, _) = board(true);
        b.delete_workflow("release-core").unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(b.workflows().len(), 1);
        assert!(b.take_refused().is_empty());
    }
}

/// The editor's calls against a stand-in core: a kept revision, a dry run of the file as typed, a save and a rejection.
#[cfg(test)]
mod editor {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use next_board::pb::Workflow;
    use next_board::workflow_writes::{Problem, Refused};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    const CANARY: &str = "name = \"Canary fired\"\non = true\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nid = \"say\"\npost = { channel = \"#security\", text = \"fired\" }\n";
    const GTM_LIVE: &str = "name = \"GTM traffic refresh\"\non = true\n\n[trigger]\nkind = \"schedule\"\n";
    const GTM_DRAFT: &str = "name = \"GTM traffic refresh\"\non = true\n\n[trigger]\nkind = \"schedule\"\n\n[[step]]\nid = \"tell\"\n";
    /// what core says to a file whose trigger it doesn't know: its whole words, colons and all
    const NOPE: &str = "line 4: trigger: no kind \"nope\": one of schedule, webhook, canary";
    /// core's 422 for a file with two kinds it doesn't know (`workflow_graph.validate`'s, as core read CANARY so changed)
    const TWO: &str = "t: Unknown kind trigger.cron.; say: Unknown kind posst.";

    fn two() -> Value {
        json!([
            {"code": "E_UNKNOWN_KIND", "at": "t", "message": "Unknown kind trigger.cron.", "fix": "Did you mean trigger.event?"},
            {"code": "E_UNKNOWN_KIND", "at": "say", "message": "Unknown kind posst.", "fix": "Did you mean post?"},
        ])
    }

    /// A workflow as the stand-in core keeps it: its revisions' files, the one that runs, and a draft turned down.
    struct Flow {
        title: String,
        files: BTreeMap<i32, String>,
        live: Option<i32>,
        rejected: Option<i32>,
    }

    impl Flow {
        fn revision(&self) -> i32 {
            *self.files.keys().last().unwrap()
        }

        fn row(&self, name: &str) -> Value {
            let mut w = json!({"id": format!("flow_{name}"), "name": name, "title": self.title, "on": self.live.is_some(), "revision": self.revision()});
            if let Some(l) = self.live {
                w["liveRevision"] = json!(l);
            }
            if let Some(r) = self.rejected {
                w["rejectedRevision"] = json!(r);
            }
            w
        }
    }

    fn q(path: &str, key: &str) -> Option<String> {
        path.split_once('?')?.1.split('&').find_map(|kv| kv.strip_prefix(&format!("{key}=")).map(str::to_string))
    }

    /// canary at revision 12, which runs (11 kept before it); gtm-traffic-refresh at 14, an agent's draft beside 13,
    /// which runs. A save from the newest revision (0: a new one) makes the next, which runs when it says on, else
    /// it's core's 409 with the revision it has; a file with an unknown trigger is its 422, one with `posst` its 422
    /// with two problems, and `boom` a 500 with no error in it. A rejection takes the draft waiting, a 409 for an
    /// older one, else its 422.
    fn core() -> (String, next_device::stand_in::Seen) {
        let flows = Arc::new(Mutex::new(BTreeMap::from([
            ("canary".to_string(), Flow {
                title: "Canary fired".into(),
                files: BTreeMap::from([(11, CANARY.replace("fired\"", "went off\"")), (12, CANARY.to_string())]),
                live: Some(12),
                rejected: None,
            }),
            ("gtm-traffic-refresh".to_string(), Flow {
                title: "GTM traffic refresh".into(),
                files: BTreeMap::from([(13, GTM_LIVE.to_string()), (14, GTM_DRAFT.to_string())]),
                live: Some(13),
                rejected: None,
            }),
        ])));
        next_device::stand_in::core(move |method, path, body| {
            let route = path.split('?').next().unwrap();
            let mut flows = flows.lock().unwrap();
            let named = body["workflow"]["name"].as_str().unwrap_or_default().to_string();
            let refused = |status: u16, code: &str, message: &str| (status, json!({"error": {"code": code, "message": message}}));
            let bad_file = |text: &str| match text {
                t if t.contains("\"nope\"") => Some(refused(422, "invalid_argument", NOPE)),
                t if t.contains("posst") => Some((422, json!({"error": {"code": "invalid_request", "message": TWO, "problems": two()}}))),
                "boom" => Some((500, Value::Null)),
                _ => None,
            };
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/workflowSchema") => {
                    (200, json!({"workflowSchema": serde_json::to_value(next_board::FixtureBoard::new().workflow_schema()).unwrap()}))
                }
                ("GET", "/v1/workspaces/ws_1/workflows") => (200, json!({"workflows": flows.iter().map(|(n, f)| f.row(n)).collect::<Vec<_>>()})),
                ("GET", r) if r.starts_with("/v1/workspaces/ws_1/workflows/") && r.ends_with("/events") => {
                    let name = r.trim_start_matches("/v1/workspaces/ws_1/workflows/").trim_end_matches("/events");
                    let events = next_board::FixtureBoard::new().workflow_events(name);
                    (200, json!({"events": serde_json::to_value(events).unwrap()}))
                }
                ("GET", "/v1/workspaces/ws_1/workflows:get") => {
                    let name = q(path, "workflow").unwrap_or_default();
                    let Some(f) = flows.get(&name) else { return refused(404, "not_found", "no such workflow") };
                    let rev = q(path, "revision").map_or(f.revision(), |r| r.parse().unwrap());
                    match f.files.get(&rev) {
                        Some(text) => (200, json!({"workflow": f.row(&name), "file": {"revision": rev, "text": text}})),
                        None => refused(404, "not_found", &format!("{name} has no revision {rev}")),
                    }
                }
                ("POST", "/v1/workspaces/ws_1/workflows:test") => {
                    std::thread::sleep(Duration::from_millis(100));
                    let text = body["text"].as_str().unwrap_or_default();
                    if let Some(no) = bad_file(text) {
                        return no;
                    }
                    (200, json!({"event": {"sample": true}, "steps": [{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "would": format!("post {} lines", text.lines().count())}]}))
                }
                ("POST", "/v1/workspaces/ws_1/workflows:save") => {
                    std::thread::sleep(Duration::from_millis(150));
                    let text = body["text"].as_str().unwrap_or_default().to_string();
                    if let Some(no) = bad_file(&text) {
                        return no;
                    }
                    let from = body["revision"].as_i64().map(|r| r as i32);
                    let at = flows.get(&named).map(Flow::revision);
                    match (at, from) {
                        (Some(at), Some(from)) if at != from => {
                            (409, json!({"error": {"code": "conflict", "message": format!("{named} is at revision {at} now"), "revision": at}}))
                        }
                        (None, Some(r)) if r != 0 => refused(404, "not_found", "no such workflow"),
                        _ => {
                            let on = text.contains("on = true");
                            let f = flows.entry(named.clone()).or_insert_with(|| Flow { title: named.clone(), files: BTreeMap::from([(0, String::new())]), live: None, rejected: None });
                            f.files.remove(&0);
                            let next = f.files.keys().last().map_or(1, |r| r + 1);
                            f.files.insert(next, text);
                            f.live = if on { Some(next) } else { None };
                            (200, json!({"workflow": f.row(&named), "saved": true}))
                        }
                    }
                }
                ("POST", "/v1/workspaces/ws_1/workflows:reject") => {
                    std::thread::sleep(Duration::from_millis(150));
                    let rev = body["revision"].as_i64().unwrap_or_default() as i32;
                    let Some(f) = flows.get_mut(&named) else { return refused(404, "not_found", "no such workflow") };
                    if rev == f.revision() && f.live != Some(rev) && f.rejected != Some(rev) {
                        f.rejected = Some(rev);
                        (200, json!({"workflow": f.row(&named)}))
                    } else if rev < f.revision() && f.live != Some(rev) {
                        refused(409, "conflict", &format!("{named} has a newer revision, {}", f.revision()))
                    } else {
                        refused(422, "failed_precondition", &format!("Revision {rev} of {named} isn't a draft waiting: it's the one that runs"))
                    }
                }
                _ => (200, json!({})),
            }
        })
    }

    fn board() -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("the workflows", || b.workflows().len() == 2);
        (b, seen)
    }

    /// The editor's schema (GetWorkflowSchema): none at first, asked for once, then each trigger and step with its
    /// fields, as core sends them
    #[test]
    fn the_schema_is_read_once_when_first_asked_for() {
        let (b, seen) = board();
        let asked = || seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.ends_with("/workflowSchema")).count();
        assert!(b.workflow_schema().steps.is_empty(), "none until it's read");
        until("the schema", || !b.workflow_schema().steps.is_empty());
        let s = b.workflow_schema();
        assert_eq!((s.triggers.len(), s.steps.len(), s.nodes.len()), (4, 7, 20));
        assert!(s.board_events.iter().any(|e| e == "post.created"));
        b.workflow_schema();
        assert_eq!(asked(), 1, "read once");
    }

    /// The Filter's sample events (ListWorkflowEvents): none at first, asked for once per workflow, then what its
    /// trigger saw, newest first, as core sends them
    #[test]
    fn a_workflows_trigger_events_are_read_once_when_first_asked_for() {
        let (b, seen) = board();
        let asked = || seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains("events")).map(|(_, p, _)| p.clone()).collect::<Vec<_>>();
        assert!(b.workflow_events("release-push-checks").is_empty(), "none until they're read");
        until("its events", || !b.workflow_events("release-push-checks").is_empty());
        let want = next_board::FixtureBoard::new().workflow_events("release-push-checks");
        assert_eq!(b.workflow_events("release-push-checks"), want, "as core sent them, newest first");
        b.workflow_events("release-push-checks");
        assert_eq!(asked(), ["/v1/workspaces/ws_1/workflows/release-push-checks/events"], "read once");
    }

    /// The writes sent to a route (`:save`), their bodies without the workspace the client puts in.
    fn sent(seen: &next_device::stand_in::Seen, verb: &str) -> Vec<Value> {
        let all = seen.lock().unwrap().clone();
        all.into_iter()
            .filter(|(m, p, _)| m == "POST" && p == &format!("/v1/workspaces/ws_1/workflows{verb}"))
            .map(|(_, _, mut b)| {
                b.as_object_mut().unwrap().remove("workspace");
                b
            })
            .collect()
    }

    /// How many times a path (with its query) was read.
    fn reads(seen: &next_device::stand_in::Seen, path: &str) -> usize {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p == path).count()
    }

    fn row(b: &LiveBoard, name: &str) -> Workflow {
        b.workflows().into_iter().find(|w| w.name == name).unwrap_or_else(|| panic!("no {name} in the list"))
    }

    fn file(got: &next_board::pb::GetWorkflowResponse) -> (i32, String) {
        let f = got.file.as_option().unwrap();
        (f.revision, f.text.clone())
    }

    #[test]
    fn a_kept_revision_is_read_once_when_first_asked_for_and_one_core_hasnt_isnt_asked_again() {
        let (b, seen) = board();
        let at = |r: i32| format!("/v1/workspaces/ws_1/workflows:get?workflow=gtm-traffic-refresh&revision={r}");
        assert_eq!(b.workflow_revision("gtm-traffic-refresh", 13), None, "asked for, not here yet");
        until("revision 13", || b.workflow_revision("gtm-traffic-refresh", 13).is_some());
        assert_eq!(file(&b.workflow_revision("gtm-traffic-refresh", 13).unwrap()), (13, GTM_LIVE.to_string()), "the one that runs, beside the draft");
        until("the newest", || b.workflow("gtm-traffic-refresh").is_some());
        assert_eq!(file(&b.workflow("gtm-traffic-refresh").unwrap()), (14, GTM_DRAFT.to_string()), "workflow(): still the newest");
        for _ in 0..5 {
            b.workflow_revision("gtm-traffic-refresh", 13);
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reads(&seen, &at(13)), 1, "read once: a revision doesn't change");
        // one core hasn't: none, and not asked again
        assert_eq!(b.workflow_revision("gtm-traffic-refresh", 99), None);
        until("core's 404", || reads(&seen, &at(99)) == 1);
        std::thread::sleep(Duration::from_millis(300));
        for _ in 0..5 {
            assert_eq!(b.workflow_revision("gtm-traffic-refresh", 99), None);
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reads(&seen, &at(99)), 1, "none, kept");
        assert_eq!(b.error(), None, "a revision that isn't there isn't the board failing");
        assert_eq!(b.workflow_revision("gtm-traffic-refresh", 0), None, "no revision 0");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reads(&seen, &at(0)), 0, "not asked: core reads revisions from 1");
    }

    #[test]
    fn a_dry_run_of_the_file_as_typed_comes_by_its_ticket_and_a_refusal_in_cores_whole_words() {
        let (mut b, seen) = board();
        let typed = "name = \"Fresh\"\non = false\n\n[trigger]\nkind = \"schedule\"\n";
        let t = b.test_workflow_text("new", typed).unwrap();
        assert_eq!(b.tested(t), None, "on its way");
        until("the answer", || b.tested(t).is_some());
        let d = b.tested(t).unwrap().unwrap();
        assert_eq!((d.steps[0].step.as_str(), d.steps[0].kind.as_str(), d.steps[0].would.as_str()), ("say", "post", "post 5 lines"));
        assert_eq!(d.event, r#"{"sample":true}"#);
        assert_eq!(sent(&seen, ":test"), [json!({"workflow": {"name": "new"}, "text": typed})], "TestWorkflow {{workflow, text}}, no event: the last its trigger saw");
        let bad = b.test_workflow_text("canary", "name = \"Canary fired\"\n\n[trigger]\nkind = \"nope\"\n").unwrap();
        assert_ne!(bad, t, "each its own ticket");
        until("the refusal", || b.tested(bad).is_some());
        assert_eq!(b.tested(bad), Some(Err(Refused { status: 422, message: NOPE.into(), ..Default::default() })));
        assert_eq!(sent(&seen, ":test")[1]["workflow"], json!({"name": "canary"}));
        assert!(b.take_refused().is_empty(), "the editor says it");
        assert_eq!(b.saved(t), None, "a dry run's ticket isn't a save's");
    }

    #[test]
    fn a_save_waits_for_core_then_its_workflow_is_the_rows_and_its_file_is_read_again() {
        let (mut b, seen) = board();
        let newest = "/v1/workspaces/ws_1/workflows:get?workflow=canary";
        until("canary's file", || b.workflow("canary").is_some());
        until("revision 11", || b.workflow_revision("canary", 11).is_some());
        let edited = CANARY.replace("#security", "#ops");
        let t = b.save_workflow("canary", &edited, 12).unwrap();
        assert_eq!(b.saved(t), None, "on its way");
        assert_eq!(row(&b, "canary").revision, 12, "not shown before core answers");
        assert_eq!(file(&b.workflow("canary").unwrap()).0, 12, "the file as read, till then");
        until("the answer", || b.saved(t).is_some());
        let w = b.saved(t).unwrap().unwrap();
        assert_eq!((w.name.as_str(), w.revision, w.live_revision, w.on), ("canary", 13, Some(13), true), "core's workflow");
        let r = row(&b, "canary");
        assert_eq!((r.revision, r.live_revision), (13, Some(13)), "core's row in the list");
        assert_eq!(b.workflows().len(), 2);
        assert_eq!(sent(&seen, ":save"), [json!({"workflow": {"name": "canary"}, "text": edited, "revision": 12})]);
        until("the file read again", || b.workflow("canary").is_some_and(|g| file(&g).0 == 13));
        assert_eq!(file(&b.workflow("canary").unwrap()), (13, edited.clone()));
        assert_eq!(reads(&seen, newest), 2, "once before, once after");
        until("revision 11 read again", || b.workflow_revision("canary", 11).is_some_and(|g| g.workflow.as_option().is_some_and(|w| w.live_revision == Some(13))));
        assert!(b.take_refused().is_empty());
        // from the revision before: core's 409, with the revision it has; nothing changes
        let stale = b.save_workflow("canary", &edited, 12).unwrap();
        until("the 409", || b.saved(stale).is_some());
        assert_eq!(b.saved(stale), Some(Err(Refused { status: 409, message: "canary is at revision 13 now".into(), revision: Some(13), ..Default::default() })));
        assert_eq!(row(&b, "canary").revision, 13);
        // a file core can't take: its whole words
        let bad = b.save_workflow("canary", "name = \"Canary fired\"\n\n[trigger]\nkind = \"nope\"\n", 13).unwrap();
        until("the refusal", || b.saved(bad).is_some());
        assert_eq!(b.saved(bad), Some(Err(Refused { status: 422, message: NOPE.into(), ..Default::default() })));
        assert_eq!(row(&b, "canary").revision, 13);
        assert!(b.take_refused().is_empty(), "the editor says it, not the list");
        assert_eq!(b.saved(99), None);
        assert_eq!(b.saved(0), None);
    }

    #[test]
    fn a_new_workflow_saved_at_revision_0_is_added_to_the_list() {
        let (mut b, seen) = board();
        let text = "name = \"Fresh\"\non = false\n\n[trigger]\nkind = \"schedule\"\n";
        let t = b.save_workflow("fresh", text, 0).unwrap();
        assert_eq!(b.workflows().len(), 2, "not shown before core answers");
        until("the answer", || b.saved(t).is_some());
        let w = b.saved(t).unwrap().unwrap();
        assert_eq!((w.name.as_str(), w.revision, w.on), ("fresh", 1, false));
        assert_eq!(b.workflows().iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["canary", "gtm-traffic-refresh", "fresh"]);
        assert_eq!(sent(&seen, ":save")[0], json!({"workflow": {"name": "fresh"}, "text": text, "revision": 0}), "0 sent: only if it's new");
        // again at 0: it's there now (core's 409)
        let again = b.save_workflow("fresh", text, 0).unwrap();
        until("the 409", || b.saved(again).is_some());
        assert_eq!(b.saved(again).unwrap().unwrap_err().revision, Some(1));
        assert_eq!(b.workflows().len(), 3, "once");
    }

    #[test]
    fn a_draft_turned_down_comes_back_from_core_with_its_row_and_its_files_read_again() {
        let (mut b, seen) = board();
        let name = "gtm-traffic-refresh";
        until("its file", || b.workflow(name).is_some());
        until("the one that runs", || b.workflow_revision(name, 13).is_some());
        let t = b.reject_workflow(name, 14).unwrap();
        assert_eq!(b.saved(t), None, "on its way");
        assert_eq!(row(&b, name).rejected_revision, None, "not shown before core answers");
        until("the answer", || b.saved(t).is_some());
        let w = b.saved(t).unwrap().unwrap();
        assert_eq!((w.revision, w.live_revision, w.rejected_revision), (14, Some(13), Some(14)), "core's workflow");
        assert_eq!(row(&b, name).rejected_revision, Some(14), "core's row in the list");
        assert_eq!(sent(&seen, ":reject"), [json!({"workflow": {"name": name}, "revision": 14})], "RejectWorkflow {{workflow, revision}}, no why");
        until("the file read again", || b.workflow(name).is_some_and(|g| g.workflow.as_option().is_some_and(|w| w.rejected_revision == Some(14))));
        until("13 read again", || b.workflow_revision(name, 13).is_some_and(|g| g.workflow.as_option().is_some_and(|w| w.rejected_revision == Some(14))));
        assert_eq!(reads(&seen, &format!("/v1/workspaces/ws_1/workflows:get?workflow={name}")), 2);
        assert_eq!(reads(&seen, &format!("/v1/workspaces/ws_1/workflows:get?workflow={name}&revision=13")), 2);
        assert!(b.take_refused().is_empty());
        // the one that runs isn't a draft: core's whole words
        let live = b.reject_workflow(name, 13).unwrap();
        until("the refusal", || b.saved(live).is_some());
        let r = b.saved(live).unwrap().unwrap_err();
        assert_eq!((r.status, r.message.as_str()), (422, format!("Revision 13 of {name} isn't a draft waiting: it's the one that runs").as_str()));
        // an older one: core's 409, no revision in it
        let old = b.reject_workflow("canary", 11).unwrap();
        until("the 409", || b.saved(old).is_some());
        assert_eq!(b.saved(old), Some(Err(Refused { status: 409, message: "canary has a newer revision, 12".into(), ..Default::default() })));
        assert_eq!(row(&b, "canary").rejected_revision, None);
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_refusal_keeps_what_core_sent_a_409s_revision_a_422s_problems_and_a_500s_status() {
        let (mut b, _) = board();
        // a save from an older revision: core's 409, with the one it has
        let t = b.save_workflow("canary", CANARY, 11).unwrap();
        until("the 409", || b.saved(t).is_some());
        let r = b.saved(t).unwrap().unwrap_err();
        assert_eq!(r, Refused { status: 409, message: "canary is at revision 12 now".into(), problems: vec![], revision: Some(12) });
        assert_eq!(r.line(), "It's changed since you opened it (revision 12). Open it again to see what changed.");
        // a file with two problems: core's 422, each where it is, to a dry run and a save alike
        let bad = CANARY.replace("kind = \"canary\"", "kind = \"cron\"").replace("post = {", "posst = {");
        let tried = b.test_workflow_text("canary", &bad).unwrap();
        let saved = b.save_workflow("canary", &bad, 12).unwrap();
        until("both", || b.tested(tried).is_some() && b.saved(saved).is_some());
        let problem = |at: &str, message: &str, fix: &str| Problem {
            at: Some(at.into()),
            message: message.into(),
            code: Some("E_UNKNOWN_KIND".into()),
            fix: Some(fix.into()),
            warning: false,
        };
        let want = Refused {
            status: 422,
            message: TWO.into(),
            problems: vec![problem("t", "Unknown kind trigger.cron.", "Did you mean trigger.event?"), problem("say", "Unknown kind posst.", "Did you mean post?")],
            revision: None,
        };
        assert_eq!(b.tested(tried), Some(Err(want.clone())));
        assert_eq!(b.saved(saved), Some(Err(want.clone())));
        assert_eq!(want.line(), TWO, "not a 409: core's words");
        // a 500 with no error in it: its status, in Swift's words
        let tried = b.test_workflow_text("canary", "boom").unwrap();
        let saved = b.save_workflow("canary", "boom", 12).unwrap();
        until("both", || b.tested(tried).is_some() && b.saved(saved).is_some());
        let want = Refused { status: 500, message: "Core answered 500.".into(), ..Default::default() };
        assert_eq!(b.tested(tried), Some(Err(want.clone())));
        assert_eq!(b.saved(saved), Some(Err(want)));
        assert_eq!(row(&b, "canary").revision, 12, "nothing saved");
        assert!(b.take_refused().is_empty(), "the editor says it");
    }

    #[test]
    fn a_clients_error_reads_as_swift_reads_cores() {
        use pointman_client::Error;
        let status = |status: u16, code: &str, more: Value| Error::Status { status, code: code.into(), message: "m".into(), more };
        let r = super::refused_of(&status(422, "invalid_request", json!({"problems": [{"message": "only a warning", "warning": true}]})));
        assert_eq!(r.problems, [Problem { message: "only a warning".into(), warning: true, ..Default::default() }]);
        assert_eq!(super::refused_of(&status(409, "conflict", json!({"revision": 7}))).revision, Some(7));
        assert_eq!(super::refused_of(&status(404, "", Value::Null)).message, "That workflow isn't there.");
        assert_eq!(super::refused_of(&status(403, "forbidden", Value::Null)), Refused { status: 403, message: "m".into(), ..Default::default() });
        let r = super::refused_of(&Error::Network("can't reach http://x: connection refused".into()));
        assert_eq!((r.status, r.message.as_str()), (0, "connection refused"), "not core's: its words, as before");
    }
}
