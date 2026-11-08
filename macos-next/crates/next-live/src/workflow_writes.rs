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

use std::collections::HashMap;
use std::sync::Arc;

use next_board::pb::{GetWorkflowResponse, ListWorkflowsResponse, Workflow};
use next_board::workflow_writes::{self, DELETE_REFUSED, DryRun, SWITCH_REFUSED, title_of};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::awake::message;
use crate::writes::{Job, Work, send, send_work};
use crate::{Shared, State, call};

/// The workflows as core has them, with the writes made here.
#[derive(Default)]
pub(crate) struct FlowsState {
    /// None until it's been read
    pub(crate) list: Option<Vec<Workflow>>,
    pub(crate) details: HashMap<String, GetWorkflowResponse>,
    /// dry runs' answers, by ticket (from 1): None while on their way
    pub(crate) tests: Vec<Option<Result<DryRun, String>>>,
}

fn flow(name: &str) -> Value {
    json!({"name": name})
}

/// The workspace's workflows (ListWorkflows), not archived ones.
pub(crate) fn workflows_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: ListWorkflowsResponse = call(client, "ListWorkflows", json!({}))?;
    shared.state.lock().unwrap().flows.list = Some(got.workflows);
    Ok(())
}

/// A workflow's newest revision, its file and graph (GetWorkflow).
pub(crate) fn workflow_of(shared: &Shared, client: &Client, name: &str) -> Result<(), String> {
    let got: GetWorkflowResponse = call(client, "GetWorkflow", json!({"workflow": flow(name)}))?;
    shared.state.lock().unwrap().flows.details.insert(name.to_string(), got);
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

/// A dry run: its ticket now, its answer by it later.
pub(crate) fn test(shared: &Arc<Shared>, client: &Client, name: &str, on: Option<bool>) -> u64 {
    let ticket = {
        let mut st = shared.state.lock().unwrap();
        st.flows.tests.push(None);
        st.flows.tests.len()
    };
    let n1 = name.to_string();
    let answer = move |st: &mut State, r: Result<DryRun, String>| {
        if let Some(slot) = st.flows.tests.get_mut(ticket - 1) {
            *slot = Some(r);
        }
    };
    let answer2 = answer;
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let mut req = json!({"workflow": flow(&n1)});
            if let Some(on) = on {
                let (text, _) = file(c, &n1)?;
                req["text"] = json!(workflow_writes::setting(on, &text));
            }
            call(c, "TestWorkflow", req)
        }),
        back: Box::new(move |st, e| {
            answer(st, Err(message(e)));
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
        let on = std::sync::Arc::new(Mutex::new(true));
        let text = |on: bool| format!("name = \"canary\"\ntitle = \"Canary fired\"\non = {on}\n\n[trigger]\nkind = \"canary\"\n\n[[step]]\nkind = \"post\"");
        next_device::stand_in::core(move |method, path, body| {
            let route = path.split('?').next().unwrap();
            let canary = |on: bool, rev: i32| json!({"id": "flow_1", "name": "canary", "title": "Canary fired", "on": on, "revision": rev});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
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
