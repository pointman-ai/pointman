//! A task's comments on core (VEL-86; next-board's tasks.rs): its own thread, made by its first comment with
//! `DiscussTask {task}` as Swift's `thread(of:)` sends it, which answers with the task, its thread set. The task in the
//! cache takes that thread at once, so the card shows it and the next comment goes straight there. Core's refusal
//! comes back in its words, and nothing is posted.

use next_board::tasks::{thread_of, with_thread};
use next_board::{Task, pb};
use pointman_client::{Client, Error};
use serde_json::json;

use crate::Shared;

/// Core's words for an error: its refusal's message alone (Swift's BoardV1.Failure), else what went wrong.
fn words(e: Error) -> String {
    match e {
        Error::Status { message, .. } if !message.trim().is_empty() => message,
        e => e.to_string(),
    }
}

/// The loaded task with this id or ref.
pub(crate) fn loaded(shared: &Shared, task: &str) -> Option<Task> {
    let st = shared.state.lock().unwrap();
    st.tasks.values().flatten().find(|t| t.id == task || t.r#ref == task).cloned()
}

/// A task as core has it now (an item event's, GetTask's: VEL-164): at its place in its project's held list, and off
/// another project's when it has moved. Core's task names its project by id alone (`project_2`), while the app holds a
/// project's list by its key (SKILL) or its id, so a list's project is found among the projects. A list whose project
/// can't be told keeps the task where it is and never takes a new one. Its place is core's order, rank then id
/// (ListTasks' `ORDER BY rank, id`), so the board's columns, which keep the list's order, show it where a fresh read
/// would. A project whose list isn't held takes it when the list is read, whole (GetTask reads that list first:
/// `task_of`).
pub(crate) fn keep(shared: &Shared, task: Task) {
    if task.id.is_empty() {
        return;
    }
    {
        let mut guard = shared.state.lock().unwrap();
        let st = &mut *guard;
        let mine = project_of(&st.projects, &task);
        for (held, list) in st.tasks.iter_mut() {
            let at = list.iter().position(|t| t.id == task.id);
            let here = match (&mine, list_project(&st.projects, held)) {
                (Some(m), Some(l)) => *m == l,
                // can't tell: it stays where it is
                _ => at.is_some(),
            };
            if let Some(i) = at {
                list.remove(i);
            }
            if here {
                let to = list.partition_point(|t| order(t) <= order(&task));
                list.insert(to, task.clone());
            }
        }
    }
    shared.changed();
}

/// The id of the task's project: core's id, else the project its key (a ref's name) names.
pub(crate) fn project_of(projects: &[pb::Project], task: &Task) -> Option<String> {
    let p = task.project.as_option()?;
    if !p.id.is_empty() {
        return Some(p.id.clone());
    }
    projects.iter().find(|x| !p.name.is_empty() && x.key.eq_ignore_ascii_case(&p.name)).map(|x| x.id.clone())
}

/// The id of the project a held list is (held by the project's key or its id, as the app asked for it).
fn list_project(projects: &[pb::Project], held: &str) -> Option<String> {
    match projects.iter().find(|p| p.id == held || p.key.eq_ignore_ascii_case(held)) {
        Some(p) => Some(p.id.clone()),
        None => held.starts_with("project_").then(|| held.to_string()),
    }
}

/// Where core puts a task in a project's list: by rank, then by its number (task_12 before task_112).
fn order(t: &Task) -> (&str, u64) {
    (t.rank.as_str(), t.id.rsplit('_').next().and_then(|n| n.parse().ok()).unwrap_or(u64::MAX))
}

/// The task's thread as the cache has it, when it has one.
pub(crate) fn known(shared: &Shared, task: &str) -> Option<String> {
    loaded(shared, task).as_ref().and_then(thread_of)
}

/// DiscussTask: the task's thread (made now, the first time), kept on the task in the cache.
pub(crate) fn discuss(shared: &Shared, client: &Client, task: &str) -> Result<String, String> {
    let id = loaded(shared, task).map(|t| t.id).unwrap_or_else(|| task.to_string());
    let req = json!({"task": {"id": id}});
    let got: pb::DiscussTaskResponse = futures::executor::block_on(client.call::<serde_json::Value, _>("DiscussTask", &req)).map_err(words)?;
    let core = got.task.into_option().ok_or("Core's answer had no task.")?;
    let thread = thread_of(&core).ok_or("Core's answer had no channel.")?;
    {
        let mut st = shared.state.lock().unwrap();
        for t in st.tasks.values_mut().flatten().filter(|t| t.id == core.id) {
            *t = with_thread(t, &thread);
        }
    }
    shared.changed();
    Ok(thread)
}

/// ListPosts {task, elsewhere}: a page of the posts about the task outside its thread, newest first, each with its
/// thread's title from what the answer links (Swift's TaskPosts.entries).
pub(crate) fn posts_about(shared: &Shared, client: &Client, task: &str) -> Result<(), String> {
    let id = loaded(shared, task).map(|t| t.id).unwrap_or_else(|| task.to_string());
    let req = json!({"task": {"id": id}, "elsewhere": true, "page": {"limit": next_board::tasks::POSTS_PAGE}});
    let got: pb::ListPostsResponse = futures::executor::block_on(client.call::<serde_json::Value, _>("ListPosts", &req)).map_err(words)?;
    let titles: std::collections::HashMap<String, String> =
        got.linked.as_option().map(|l| l.channels.iter().filter_map(|c| Some((c.id.clone(), c.name.clone()?))).collect()).unwrap_or_default();
    let posts: Vec<(next_board::Post, String)> = got
        .posts
        .into_iter()
        .map(|p| {
            let th = p.channel.as_option().map(|t| t.id.clone()).unwrap_or_default();
            let title = titles.get(&th).cloned().filter(|t| !t.is_empty()).unwrap_or_else(|| th.clone());
            (p, title)
        })
        .collect();
    shared.state.lock().unwrap().task_posts.insert(task.to_string(), posts);
    shared.changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::tasks::{comments_at, task_thread, thread_of};
    use next_board::{Board, Outgoing};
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

    /// A stand-in core with one project and two tasks: VEL-40 with no thread yet, VEL-41 with ch_43983 (the scratch
    /// thread). DiscussTask makes VEL-40's ch_900 (once: again, the same); `refuse` turns it down as core would.
    fn core(refuse: Arc<Mutex<bool>>) -> (String, next_device::stand_in::Seen) {
        let made = Arc::new(Mutex::new(false));
        next_device::stand_in::core(move |method, path, body| {
            let route = path.split('?').next().unwrap_or(path);
            let task = |id: &str, r: &str, thread: Option<&str>| {
                let mut t = json!({"id": id, "ref": r, "project": {"id": "project_1", "name": "VEL"},
                    "work": {"title": "Ship it", "kind": "task", "state": {"kind": "task", "name": "Todo", "category": "CATEGORY_TODO"}, "revision": 4}});
                if let Some(th) = thread {
                    t["work"]["thread"] = json!({"id": th});
                }
                t
            };
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/projects") => (200, json!({"projects": [{"id": "project_1", "key": "VEL"}]})),
                ("GET", "/v1/workspaces/ws_1/tasks") => (200, json!({"tasks": [task("task_40", "VEL-40", None), task("task_41", "VEL-41", Some("ch_43983"))]})),
                ("GET", _) => (200, json!({})),
                ("POST", r) if r.ends_with(":transition") => (200, json!({"task": task("task_40", "VEL-40", None), "move": {"id": "move_1"}})),
                ("POST", r) if r.ends_with(":discuss") => {
                    if *refuse.lock().unwrap() {
                        return (403, json!({"error": {"code": "permission_denied", "message": "not yours to discuss"}}));
                    }
                    *made.lock().unwrap() = true;
                    (200, json!({"task": task("task_40", "VEL-40", Some("ch_900"))}))
                }
                ("POST", "/v1/workspaces/ws_1/posts") | ("POST", "/v1/workspaces/ws_1/threads/ch_900/posts") | ("POST", "/v1/workspaces/ws_1/threads/ch_43983/posts") => {
                    let thread = body.pointer("/thread/id").cloned().unwrap_or(Value::Null);
                    (200, json!({"post": {"id": "post_5", "thread": {"id": thread}, "author": {"id": "mem_1", "name": "james"},
                        "blocks": body["blocks"].clone()}}))
                }
                _ => (404, json!({"error": {"code": "not_found", "message": format!("no {method} {route} here")}})),
            }
        })
    }

    /// What was sent, by route, its body less the workspace the client adds (GETs left out).
    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, Value)> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|(m, _, _)| m != "GET")
            .map(|(_, p, b)| {
                let mut b = b.clone();
                if let Some(o) = b.as_object_mut() {
                    o.remove("workspace");
                }
                (p.split('?').next().unwrap_or(p).to_string(), b)
            })
            .collect()
    }

    fn board(writes: Writes, refuse: bool) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core(Arc::new(Mutex::new(refuse)));
        let b = LiveBoard::open(&url, "tok").with_writes(writes);
        until("the first load", || b.loaded());
        b.tasks("VEL");
        until("the project's tasks", || b.tasks("VEL").len() == 2);
        (b, seen)
    }

    fn task(b: &LiveBoard, r: &str) -> next_board::Task {
        b.tasks("VEL").into_iter().find(|t| t.r#ref == r).unwrap()
    }

    /// The first comment: DiscussTask as Swift sends it, then the post in the thread core made; the task has its
    /// thread at once, so the next comment goes straight there and makes no other.
    #[test]
    fn the_first_comment_asks_core_for_the_tasks_thread_then_posts_in_it() {
        let (mut b, seen) = board(Writes::All, false);
        let at = comments_at(&task(&b, "VEL-40"));
        assert_eq!(at, "task:task_40");
        assert!(writes(&seen).is_empty(), "opening the card sends nothing");
        let post = b.send(&at, Outgoing { text: "On it".into(), ..Default::default() }).expect("sent");
        assert_eq!(post.thread.as_option().map(|t| t.id.clone()).as_deref(), Some("ch_900"));
        let w = writes(&seen);
        assert_eq!(w[0].0, "/v1/workspaces/ws_1/tasks/task_40:discuss", "{w:?}");
        assert_eq!(w[0].1["task"], json!({"id": "task_40"}));
        assert_eq!(w[1].1["thread"], json!({"id": "ch_900"}));
        assert_eq!(w[1].1["blocks"], json!([{"text": {"markdown": "On it"}}]));
        assert_eq!(thread_of(&task(&b, "VEL-40")).as_deref(), Some("ch_900"), "kept on the task");
        b.send(&task_thread("VEL-40"), Outgoing { text: "Done".into(), ..Default::default() }).unwrap();
        let w = writes(&seen);
        assert_eq!(w.iter().filter(|(r, _)| r.ends_with(":discuss")).count(), 1, "one thread: {w:?}");
        assert_eq!(w.len(), 3);
    }

    /// Every column a card can be moved to goes as its category's word (Swift's ProjectColumn raw values), which core's
    /// TransitionTask takes for every kind of task: its `state_for` matches a state's name, then a category, and the
    /// built-in task, bug and feature all have a state in each of the six (src/messageboard/projects/model.py's
    /// STATES_TASK; checked against core's own code for VEL-86). A kind's own state names never go out.
    #[test]
    fn each_column_goes_to_core_as_the_category_every_kind_takes() {
        let (mut b, seen) = board(Writes::All, false);
        for (name, _) in next_board::STATES {
            b.move_task("VEL-40", name).expect("a column");
        }
        until("the six moves", || writes(&seen).len() == 6);
        let to: Vec<String> = writes(&seen).iter().map(|(_, b)| b["to"].as_str().unwrap_or_default().to_string()).collect();
        assert_eq!(to, ["triage", "backlog", "todo", "active", "review", "done"]);
        assert!(writes(&seen).iter().all(|(r, _)| r == "/v1/workspaces/ws_1/tasks/task_40:transition"));
    }

    /// The card's Posts: ListPosts {task, elsewhere} as Swift asks, once; each post with its thread's title from what
    /// core links.
    #[test]
    fn a_tasks_posts_elsewhere_are_listposts_by_task_with_their_threads_titles() {
        let (url, seen) = next_device::stand_in::core(|method, path, body| {
            let route = path.split('?').next().unwrap_or(path);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                (_, r) if r.ends_with("/posts") && (body.get("task").is_some() || path.contains("task")) => (200, json!({
                    "posts": [{"id": "post_7", "channel": {"id": "ch_3"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "VEL-40 is next."}}]}],
                    "linked": {"threads": [{"id": "ch_3", "title": "Standup"}]}})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok").with_writes(Writes::Thread("ch_43983".into()));
        until("the first load", || b.loaded());
        assert!(b.task_posts("VEL-40").is_none(), "asked");
        until("its posts", || b.task_posts("VEL-40").is_some());
        let got = b.task_posts("VEL-40").unwrap();
        assert_eq!((got[0].0.id.as_str(), got[0].1.as_str()), ("post_7", "Standup"));
        let asked: Vec<Value> = seen.lock().unwrap().iter().filter(|(_, p, b)| p.contains("/posts") && (b.get("task").is_some() || p.contains("task"))).map(|(_, p, b)| json!({"path": p, "body": b})).collect();
        assert_eq!(asked.len(), 1, "{asked:?}");
    }

    /// Core turning the thread down: its words, no post, and the task still has no thread.
    #[test]
    fn a_refused_thread_says_why_in_cores_words_and_posts_nothing() {
        let (mut b, seen) = board(Writes::All, true);
        let err = b.send("task:VEL-40", Outgoing { text: "On it".into(), ..Default::default() }).unwrap_err();
        assert_eq!(err.0, "not yours to discuss");
        assert_eq!(writes(&seen).len(), 1, "DiscussTask alone");
        assert_eq!(thread_of(&task(&b, "VEL-40")), None);
    }

    /// Writes in the scratch thread only (VEL-44): a task's first comment would make a thread outside it, so it's
    /// refused here and by the client, and nothing reaches core; a task whose thread is the scratch thread takes one.
    #[test]
    fn a_scratch_only_board_makes_no_tasks_thread() {
        let scratch = Writes::Thread("ch_43983".into());
        let (mut b, seen) = board(scratch.clone(), false);
        let err = b.send("task:VEL-40", Outgoing { text: "On it".into(), ..Default::default() }).unwrap_err();
        assert!(err.0.starts_with("Not sent: Next writes only in ch_43983"), "{}", err.0);
        assert_eq!(b.discuss_task("VEL-40").unwrap_err(), err.0);
        assert!(writes(&seen).is_empty(), "nothing sent: {:?}", writes(&seen));
        // the client alone holds too
        let (url, seen2) = core(Arc::new(Mutex::new(false)));
        let mut c = LiveBoard::open(&url, "tok").with_writes(scratch.clone()).with_board_lock_only(Writes::All);
        until("the first load", || c.loaded());
        c.tasks("VEL");
        until("the project's tasks", || c.tasks("VEL").len() == 2);
        let err = c.send("task:VEL-40", Outgoing { text: "On it".into(), ..Default::default() }).unwrap_err();
        assert!(err.0.contains("not sent: Next writes only in ch_43983"), "{}", err.0);
        assert!(writes(&seen2).is_empty(), "{:?}", writes(&seen2));
        // a thread it has already: no DiscussTask, and its comment goes when it's the scratch thread
        assert_eq!(b.discuss_task("VEL-41").as_deref(), Ok("ch_43983"));
        b.send("task:VEL-41", Outgoing { text: "Here".into(), ..Default::default() }).expect("in the scratch thread");
        let w = writes(&seen);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(w[0].1["thread"], json!({"id": "ch_43983"}));
    }

    /// VEL-164: SKILL-336 couldn't be opened from a link or a search: Next read a project's first 200 open tasks once
    /// (SKILL had 212), never took core's word of a task made since, and never asked core for one it didn't hold. Now
    /// every page is read, a task made or changed since takes its place in its project's list from its event (core names
    /// the project by id alone; the list is held by its key), and one asked for by its ref (a link's) joins when core
    /// answers. No GetTask for a task the list holds already.
    #[test]
    fn a_projects_tasks_are_every_page_and_a_task_made_since_or_asked_for_joins_them() {
        // as core's typed answers have it: the project by id only, a rank, open unless said
        fn task_in(project: u32, key: &str, n: u32, rank: &str, category: &str) -> Value {
            json!({"id": format!("task_{project}{n:04}"), "ref": format!("{key}-{n}"), "project": {"id": format!("project_{project}")},
                "rank": rank, "work": {"title": "A skill", "kind": "task", "state": {"kind": "task", "name": "Backlog", "category": category}, "revision": 1}})
        }
        let task = |n: u32| task_in(2, "SKILL", n, &format!("{n:04}"), "CATEGORY_BACKLOG");
        // core out of reach for SKILL-400 until the test brings it back
        let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let still_down = down.clone();
        let (url, seen) = next_device::stand_in::core(move |method, path, _| {
            let route = path.split('?').next().unwrap_or(path);
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/projects") => {
                    (200, json!({"projects": [{"id": "project_2", "key": "SKILL"}, {"id": "project_3", "key": "GTM"}]}))
                }
                // GetTask by a ref: the twin, the ref in the query
                ("GET", "/v1/workspaces/ws_1/tasks:get") if path.contains("SKILL-336") => (200, json!({"task": task(336)})),
                // closed, in a project whose list isn't held: ListTasks never brings it
                ("GET", "/v1/workspaces/ws_1/tasks:get") if path.contains("GTM-9") => {
                    (200, json!({"task": task_in(3, "GTM", 9, "0009", "CATEGORY_DONE")}))
                }
                // a 503 while core is down (each of the client's tries), answered once it's back
                ("GET", "/v1/workspaces/ws_1/tasks:get") if path.contains("SKILL-400") => {
                    if still_down.load(std::sync::atomic::Ordering::SeqCst) {
                        (503, json!({"error": {"code": "unavailable", "message": "core is restarting"}}))
                    } else {
                        (200, json!({"task": task(400)}))
                    }
                }
                ("GET", "/v1/workspaces/ws_1/tasks") if path.contains("GTM") => {
                    (200, json!({"tasks": [task_in(3, "GTM", 1, "0001", "CATEGORY_BACKLOG")]}))
                }
                ("GET", "/v1/workspaces/ws_1/tasks") if path.contains("p2") => (200, json!({"tasks": (201..=212).map(task).collect::<Vec<_>>()})),
                ("GET", "/v1/workspaces/ws_1/tasks") => {
                    (200, json!({"tasks": (1..=200).map(task).collect::<Vec<_>>(), "page": {"next": "p2"}}))
                }
                ("GET", _) => (200, json!({})),
                _ => (404, json!({"error": {"code": "not_found", "message": format!("no {method} {route} here")}})),
            }
        });
        let gets = |of: &str| seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains("tasks:get") && p.contains(of)).count();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded() && b.projects().len() == 2);
        let refs = |b: &LiveBoard, key: &str| b.tasks(key).into_iter().map(|t| t.r#ref).collect::<Vec<_>>();
        b.tasks("SKILL");
        until("both pages", || b.tasks("SKILL").len() == 212);
        assert_eq!(refs(&b, "SKILL").last().map(String::as_str), Some("SKILL-212"), "the second page after the first");
        // made since the list was read: core's event puts it in at once, at its rank (between SKILL-100 and SKILL-101)
        let mut made = task(213);
        made["rank"] = json!("0100.5");
        crate::apply(&b.shared, serde_json::from_value(json!({"itemCreated": {"task": made.clone()}})).unwrap());
        assert_eq!(refs(&b, "SKILL")[99..102], ["SKILL-100", "SKILL-213", "SKILL-101"], "at its rank, not at the end");
        // moved to another state: in place, not twice
        made["work"]["state"] = json!({"kind": "task", "name": "Todo", "category": "CATEGORY_TODO"});
        crate::apply(&b.shared, serde_json::from_value(json!({"itemMoved": {"move": {"id": "move_1"}, "task": made}})).unwrap());
        let held: Vec<_> = b.tasks("SKILL").into_iter().filter(|t| t.r#ref == "SKILL-213").collect();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].work.as_option().and_then(|w| w.state.as_option()).map(|s| s.name.as_str()), Some("Todo"));
        assert_eq!(refs(&b, "SKILL")[100], "SKILL-213", "where it was");
        // changed: kept in place in the list held by its key, though core names its project by id
        let mut renamed = task(5);
        renamed["work"]["title"] = json!("Renamed");
        crate::apply(&b.shared, serde_json::from_value(json!({"itemUpdated": {"task": renamed}})).unwrap());
        assert_eq!(b.tasks("SKILL").len(), 213, "nothing taken off");
        assert_eq!(b.tasks("SKILL")[4].work.as_option().map(|w| w.title.clone()).as_deref(), Some("Renamed"));
        // one the list hasn't got (made while the stream was away): asked for by its ref, it joins when core answers
        b.want_task("SKILL-336");
        until("SKILL-336 from GetTask", || refs(&b, "SKILL").contains(&"SKILL-336".to_string()));
        assert_eq!(gets("SKILL-336"), 1, "asked once");
        // closed, its project's list not held: that list is read, and the closed task joins it, after the open one
        b.want_task("GTM-9");
        until("GTM-9 from GetTask", || super::loaded(&b.shared, "GTM-9").is_some());
        assert_eq!(refs(&b, "GTM"), ["GTM-1", "GTM-9"]);
        assert!(next_board::task_close::closed(&b.tasks("GTM")[1]), "in Done, as core has it");
        // a failed ask isn't the end of it: asked again, it joins. One ask is the client's own tries of a read that
        // gets a 5xx (pointman-client http.rs: TRIES, 3, 2 s then 4 s apart), so core stays down for all of them; the
        // app adds none of its own until the next ask.
        b.want_task("SKILL-400");
        let pending = || b.shared.state.lock().unwrap().asked.contains(&crate::Want::Task("SKILL-400".into()));
        until("the failed ask", || gets("SKILL-400") == 3 && !pending());
        assert!(super::loaded(&b.shared, "SKILL-400").is_none());
        down.store(false, std::sync::atomic::Ordering::SeqCst);
        b.want_task("SKILL-400");
        until("SKILL-400, asked again", || super::loaded(&b.shared, "SKILL-400").is_some());
        assert_eq!(gets("SKILL-400"), 4, "asked once more, answered the first time");
    }
}
