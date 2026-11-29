//! Closing and deleting a task on core (VEL-104; next_board::task_close), as the Swift app sends them: TransitionTask
//! {task, to: "done", outcome, duplicate_of} and DeleteTask {task}. Each shows here at once, in every list that holds
//! the task (closed, or gone), then goes on the writer (writes.rs) in order. One core turns down is put back unless it's
//! been changed since (a delete core says is gone already stays gone), its line waiting for the app.

use std::sync::Arc;

use next_board::Task;
use next_board::task_close::{self as tc, TaskClose};
use pointman_client::Client;

use crate::Shared;
use crate::writes::{Job, not_found, send, words};

/// Closed at once, then TransitionTask with its outcome.
pub(crate) fn close(shared: &Arc<Shared>, client: &Client, task: &str, how: TaskClose) -> Result<(), String> {
    let (id, r, was, made) = {
        let mut st = shared.state.lock().unwrap();
        let first = st.tasks.values().flatten().find(|t| t.id == task || t.r#ref == task).cloned().ok_or(tc::NO_TASK)?;
        if tc::closed(&first) {
            return Err(tc::ALREADY_CLOSED.into());
        }
        let made = tc::closed_task(&first, &how, &next_board::iso(next_board::unix_now())).ok_or(tc::NO_TASK)?;
        for t in st.tasks.values_mut().flatten().filter(|t| t.id == first.id) {
            *t = made.clone();
        }
        (first.id.clone(), first.r#ref.clone(), first, made)
    };
    shared.changed();
    let back_id = id.clone();
    let line = tc::close_refused(&r);
    send(shared, client, Job {
        method: "TransitionTask",
        req: tc::close_request(&id, &how),
        late: None,
        back: Box::new(move |st, e| {
            let mut put = false;
            for t in st.tasks.values_mut().flatten().filter(|t| t.id == back_id) {
                if *t == made {
                    *t = was.clone();
                    put = true;
                }
            }
            put.then(|| format!("{line}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// Gone from every list at once, then DeleteTask; back where it was if core turns it down.
pub(crate) fn delete(shared: &Arc<Shared>, client: &Client, task: &str) -> Result<(), String> {
    let (id, r, gone) = {
        let mut st = shared.state.lock().unwrap();
        if st.owns_workspace == Some(false) {
            return Err(tc::OWNERS_ONLY.into());
        }
        let mut gone: Vec<(String, usize, Task)> = vec![];
        for (project, list) in st.tasks.iter_mut() {
            if let Some(at) = list.iter().position(|t| t.id == task || t.r#ref == task) {
                gone.push((project.clone(), at, list.remove(at)));
            }
        }
        let Some((_, _, t)) = gone.first() else { return Err(tc::NO_TASK.into()) };
        (t.id.clone(), t.r#ref.clone(), gone)
    };
    shared.changed();
    let line = tc::delete_refused(&r);
    send(shared, client, Job {
        method: "DeleteTask",
        req: tc::delete_request(&id),
        late: None,
        back: Box::new(move |st, e| {
            if not_found(e) {
                return None;
            }
            for (project, at, t) in gone {
                let list = st.tasks.entry(project).or_default();
                if !list.iter().any(|x| x.id == t.id) {
                    let at = at.min(list.len());
                    list.insert(at, t);
                }
            }
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// Off its board at once, then MoveTask at the revision it was read at; its new project's tasks are read again the
/// next time they're shown (it's there, with its new ref); back where it was if core turns it down.
pub(crate) fn move_project(shared: &Arc<Shared>, client: &Client, task: &str, project: &str, epic: Option<&str>) -> Result<(), String> {
    let (id, r, gone, revision) = {
        let mut st = shared.state.lock().unwrap();
        let first = st.tasks.values().flatten().find(|t| t.id == task || t.r#ref == task).cloned().ok_or(tc::NO_TASK)?;
        if first.project.as_option().is_some_and(|p| p.name == project) {
            return Err(tc::SAME_PROJECT.into());
        }
        let revision = next_board::task_writes::revision(&first);
        let mut gone: Vec<(String, usize, Task)> = vec![];
        for (key, list) in st.tasks.iter_mut() {
            if let Some(at) = list.iter().position(|t| t.id == first.id) {
                gone.push((key.clone(), at, list.remove(at)));
            }
        }
        (first.id.clone(), first.r#ref.clone(), gone, revision)
    };
    shared.changed();
    let line = tc::move_refused(&r);
    let to = project.to_string();
    send(shared, client, Job {
        method: "MoveTask",
        req: tc::move_request(&id, project, epic, revision),
        late: None,
        back: Box::new(move |st, e| {
            for (key, at, t) in gone {
                let list = st.tasks.entry(key).or_default();
                if !list.iter().any(|x| x.id == t.id) {
                    let at = at.min(list.len());
                    list.insert(at, t);
                }
            }
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(move |st, _| {
            st.tasks.remove(&to);
        }),
    });
    Ok(())
}

/// A project archived (or restored) at once, then ArchiveProject or RestoreProject; back as it was if core turns it
/// down.
pub(crate) fn archive_project(shared: &Arc<Shared>, client: &Client, key: &str, archive: bool) -> Result<(), String> {
    use next_board::project_writes as pw;
    let (was, made) = {
        let mut st = shared.state.lock().unwrap();
        let p = st.projects.iter_mut().find(|p| p.key == key || p.id == key).ok_or("That project isn't loaded here")?;
        if pw::archived(p) == archive {
            return Ok(());
        }
        let was = p.clone();
        let made = pw::with_archive(&was, archive, next_board::unix_now());
        *p = made.clone();
        (was, made)
    };
    shared.changed();
    let (line, id, req) = (pw::refused(&was.key, archive), was.id.clone(), pw::request(&was.key));
    send(shared, client, Job {
        method: pw::method(archive),
        req,
        late: None,
        back: Box::new(move |st, e| {
            let p = st.projects.iter_mut().find(|p| p.id == id)?;
            if *p != made {
                return None;
            }
            *p = was;
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// A project's Auto mode at once, then UpdateProject {changes: {auto}, update_mask: auto}; back if core turns it down.
pub(crate) fn set_auto(shared: &Arc<Shared>, client: &Client, key: &str, on: bool) -> Result<(), String> {
    use next_board::project_writes as pw;
    let (was, made) = {
        let mut st = shared.state.lock().unwrap();
        let p = st.projects.iter_mut().find(|p| p.key == key || p.id == key).ok_or("That project isn't loaded here")?;
        if p.auto == on {
            return Ok(());
        }
        let was = p.clone();
        p.auto = on;
        (was, p.clone())
    };
    shared.changed();
    let (line, id, req) = (pw::auto_refused(&was.key), was.id.clone(), pw::auto_request(&was.key, on));
    send(shared, client, Job {
        method: "UpdateProject",
        req,
        late: None,
        back: Box::new(move |st, e| {
            let p = st.projects.iter_mut().find(|p| p.id == id)?;
            if *p != made {
                return None;
            }
            *p = was;
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// A run a link names (GetRun): kept, so its link opens its thread; one core can't find or show is kept as gone. Out of
/// reach, nothing is kept, so the link asks again.
pub(crate) fn run_of(shared: &Shared, client: &Client, id: &str) -> Result<(), String> {
    let got = crate::call::<next_board::pb::GetRunResponse>(client, "GetRun", serde_json::json!({"run": {"id": id}}));
    let place = match got {
        Ok(r) => r.run.as_option().cloned().ok_or_else(|| next_board::thread_writes::RUN_GONE.to_string()),
        Err(e) if not_found(&e) || e.contains("permission") || e.contains("403") => Err(next_board::thread_writes::RUN_GONE.to_string()),
        Err(e) => return Err(e),
    };
    shared.state.lock().unwrap().runs_asked.insert(id.to_string(), place);
    Ok(())
}

/// The open initiatives in core's order (ListInitiatives): the Roadmap's headings (next-projects roadmap.rs).
pub(crate) fn initiatives_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: next_board::pb::ListInitiativesResponse = crate::call(client, "ListInitiatives", serde_json::json!({"page": {"limit": 100}}))?;
    shared.state.lock().unwrap().initiatives = Some(got.initiatives);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use next_board::Board;
    use next_board::task_close::{TaskClose, closed};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    type Sent = Arc<Mutex<Vec<(String, String, Value)>>>;

    /// A stand-in core with VEL's two open tasks, noting each write, turning down those whose body has `refuse`.
    fn core(refuse: &'static str) -> (String, Sent) {
        let sent: Sent = Arc::default();
        let seen = sent.clone();
        let task = |n: u32, title: &str| {
            json!({"id": format!("task_{n}"), "ref": format!("VEL-{n}"), "project": {"id": "project_1", "name": "VEL"},
                   "work": {"title": title, "kind": "task", "state": {"kind": "task", "name": "Todo", "category": "CATEGORY_TODO"}, "revision": 1}})
        };
        let tasks = json!({"tasks": [task(1, "One"), task(2, "Two")]});
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/projects") => (200, json!({"projects": [{"id": "project_1", "key": "VEL"}]})),
                ("GET", r) if r.ends_with("/tasks") => (200, tasks.clone()),
                ("GET", _) => (200, json!({})),
                (m, p) => {
                    seen.lock().unwrap().push((m.to_string(), p.to_string(), body.clone()));
                    if !refuse.is_empty() && (p.contains(refuse) || body.to_string().contains(refuse)) {
                        return (422, json!({"error": {"code": "invalid_request", "message": "it has items under it"}}));
                    }
                    (200, json!({}))
                }
            }
        });
        (url, sent)
    }

    fn open(url: &str) -> LiveBoard {
        let b = LiveBoard::open(url, "tok");
        wait_for("VEL's tasks", || b.tasks("VEL").len() == 2);
        b
    }

    #[test]
    fn closing_shows_it_closed_at_once_and_tells_core_its_outcome() {
        let (url, sent) = core("");
        let mut b = open(&url);
        b.close_task("task_1", TaskClose::NotNeeded).unwrap();
        assert!(b.tasks("VEL").iter().any(|t| t.id == "task_1" && closed(t)), "closed at once");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (_, path, body) = sent.lock().unwrap()[0].clone();
        assert!(path.contains("task_1") && body.to_string().contains("OUTCOME_NOT_PLANNED"), "{path} {body}");
        assert!(b.close_task("task_1", TaskClose::Done).is_err(), "closed already");
    }

    #[test]
    fn move_to_project_takes_it_off_its_board_and_tells_core_where() {
        let (url, sent) = core("");
        let mut b = open(&url);
        b.move_to_project("task_1", "GTM", Some("epic_9")).unwrap();
        assert!(b.tasks("VEL").iter().all(|t| t.id != "task_1"), "off VEL's board at once");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (_, path, body) = sent.lock().unwrap()[0].clone();
        let said = format!("{path} {body}");
        assert!(said.contains("task_1") && said.contains("GTM") && said.contains("epic_9"), "{said}");
    }

    #[test]
    fn archiving_a_project_shows_at_once_and_tells_core() {
        let (url, sent) = core("");
        let mut b = open(&url);
        wait_for("the projects", || !b.projects().is_empty());
        b.archive_project("VEL", true).unwrap();
        assert!(b.projects().iter().any(|p| p.key == "VEL" && next_board::project_writes::archived(p)), "at once");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (_, path, body) = sent.lock().unwrap()[0].clone();
        assert!(format!("{path} {body}").contains("VEL") && path.to_lowercase().contains("archive"), "{path} {body}");
    }

    #[test]
    fn a_delete_core_turns_down_comes_back_where_it_was() {
        let (url, _) = core("task_2");
        let mut b = open(&url);
        b.delete_task("task_2").unwrap();
        assert_eq!(b.tasks("VEL").len(), 1, "gone at once");
        wait_for("put back", || b.tasks("VEL").len() == 2);
        assert_eq!(b.tasks("VEL")[1].id, "task_2", "where it was");
        assert!(b.take_refused().iter().any(|l| l == "Couldn't delete VEL-2: it has items under it"));
    }
}
