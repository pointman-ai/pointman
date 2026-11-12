//! Closing and deleting a task (VEL-104; MB-576), as the Swift app does them (Projects.swift's `close` and `delete`,
//! ProjectBoard.swift's TaskCloseItems):
//!   - Close as › Done, Not needed, or Duplicate of… another: TransitionTask {task, to: "done", outcome, duplicate_of},
//!     shown closed at once ("VEL-40 closed: not needed"); only an open task
//!   - Delete…: DeleteTask {task}, asked first ("Delete VEL-40?"), gone at once; only for the workspace's owners and
//!     admins (core refuses others, and one with items under it)
//!   - Move to Project…, then an epic there or none (MB-627): MoveTask {task, to, epic, revision}; it leaves its board
//!     at once, keeps its thread, posts and links, gets a ref in its new project, and its old one still opens it
//!
//! One core turns down is put back, unless it's been changed since, its line in `take_refused` ("Couldn't close VEL-40:
//! …", core's words).

use serde_json::{Value, json};

use crate::writes::Back;
use crate::{FixtureBoard, Task, pb};

/// How a task is closed (TaskClose): done, not needed, or as a duplicate of another (its original's id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaskClose {
    Done,
    NotNeeded,
    Duplicate(String),
}

impl TaskClose {
    /// core's `outcome`
    pub fn outcome(&self) -> &'static str {
        match self {
            TaskClose::Done => "OUTCOME_COMPLETED",
            TaskClose::NotNeeded => "OUTCOME_NOT_PLANNED",
            TaskClose::Duplicate(_) => "OUTCOME_DUPLICATE",
        }
    }

    /// after "closed:" (`of`: the original's ref)
    pub fn words(&self, of: &str) -> String {
        match self {
            TaskClose::Done => "done".into(),
            TaskClose::NotNeeded => "not needed".into(),
            TaskClose::Duplicate(_) => format!("duplicate of {of}"),
        }
    }
}

/// TransitionTask's request for a close.
pub fn close_request(task: &str, how: &TaskClose) -> Value {
    let mut v = json!({"task": {"id": task}, "to": "done", "outcome": how.outcome()});
    if let TaskClose::Duplicate(of) = how {
        v["duplicateOf"] = json!({"id": of});
    }
    v
}

pub fn delete_request(task: &str) -> Value {
    json!({"task": {"id": task}})
}

/// "VEL-40 closed: not needed", as Swift's Undo toast says it (`of`: a duplicate's original's ref).
pub fn closed_line(r: &str, how: &TaskClose, of: &str) -> String {
    format!("{r} closed: {}", how.words(of))
}

pub fn close_refused(r: &str) -> String {
    format!("Couldn't close {r}")
}

pub fn delete_refused(r: &str) -> String {
    format!("Couldn't delete {r}")
}

/// Delete…'s question and what it says under it (Projects.swift's alert).
pub fn delete_ask(r: &str) -> String {
    format!("Delete {r}?")
}

pub fn delete_detail(title: &str) -> String {
    format!("\u{201c}{title}\u{201d} goes for good, with its moves, evidence and links. This can't be undone.")
}

/// "VEL-40 deleted"
pub fn deleted_line(r: &str) -> String {
    format!("{r} deleted")
}

pub const ALREADY_CLOSED: &str = "It's closed already: move it to open it again";
pub const OWNERS_ONLY: &str = "Only the workspace's owners and admins can delete tasks";
pub const NO_TASK: &str = "Pick a task first";

/// MoveTask's request: to the project by its key, under an epic of it or none, at the revision it was read at.
pub fn move_request(task: &str, project: &str, epic: Option<&str>, revision: i64) -> Value {
    let mut v = json!({"task": {"id": task}, "to": {"name": project}});
    if let Some(e) = epic {
        v["epic"] = json!({"id": e});
    }
    if revision > 0 {
        v["revision"] = json!(revision);
    }
    v
}

/// "VEL-40 moved to GTM"
pub fn moved_line(r: &str, project: &str) -> String {
    format!("{r} moved to {project}")
}

pub fn move_refused(r: &str) -> String {
    format!("Couldn't move {r}")
}

pub const SAME_PROJECT: &str = "It's in that project already";

/// A task as it is once moved to `project` (by key), under `epic` or none, as `r` there; its old ref among its past.
pub fn moved_task(t: &Task, project: &str, r: &str, epic: Option<&str>) -> Option<Task> {
    let mut v = serde_json::to_value(t).ok()?;
    let o = v.as_object_mut()?;
    o.insert("project".into(), json!({"name": project}));
    let mut past: Vec<Value> = o.get("pastRefs").and_then(Value::as_array).cloned().unwrap_or_default();
    past.push(json!(t.r#ref));
    o.insert("pastRefs".into(), Value::Array(past));
    o.insert("ref".into(), json!(r));
    match epic {
        Some(e) => o.insert("epic".into(), json!({"id": e})),
        None => o.remove("epic"),
    };
    serde_json::from_value(v).ok()
}

/// Whether a task is closed: its state's category done or dropped (Swift's `closed`).
pub fn closed(t: &Task) -> bool {
    t.work.as_option().and_then(|w| w.state.as_option()).is_some_and(|s| s.category == pb::Category::CATEGORY_DONE || s.category == pb::Category::CATEGORY_DROPPED)
}

/// A task closed as core's answer would have it: in Done, with its outcome (and its original).
pub fn closed_task(t: &Task, how: &TaskClose, now: &str) -> Option<Task> {
    let done = crate::task_writes::moved(t, "Done", "CATEGORY_DONE", now)?;
    let mut v = serde_json::to_value(&done).ok()?;
    v.pointer_mut("/work")?.as_object_mut()?.insert("outcome".into(), json!(how.outcome()));
    if let TaskClose::Duplicate(of) = how {
        v.as_object_mut()?.insert("duplicateOf".into(), json!({"id": of}));
    }
    serde_json::from_value(v).ok()
}

impl FixtureBoard {
    pub(crate) fn write_close(&mut self, task: &str, how: &TaskClose) -> Result<(), String> {
        let at = self.tasks.iter().position(|t| t.id == task || t.r#ref == task).ok_or(NO_TASK)?;
        let was = self.tasks[at].clone();
        if closed(&was) {
            return Err(ALREADY_CLOSED.into());
        }
        let made = closed_task(&was, how, "2026-11-07T09:00:00Z").ok_or(NO_TASK)?;
        self.tasks[at] = made.clone();
        self.changes += 1;
        let of = match how {
            TaskClose::Duplicate(of) => format!(" duplicate_of={of}"),
            _ => String::new(),
        };
        let line = close_refused(&was.r#ref);
        self.answer(format!("TransitionTask {} to=done outcome={}{of}", was.r#ref, how.outcome()), Some(Back::Task { was: Box::new(was), made: Box::new(made) }), &line);
        Ok(())
    }

    pub(crate) fn write_delete(&mut self, task: &str) -> Result<(), String> {
        if !self.workspace.owns() {
            return Err(OWNERS_ONLY.into());
        }
        let at = self.tasks.iter().position(|t| t.id == task || t.r#ref == task).ok_or(NO_TASK)?;
        let gone = self.tasks.remove(at);
        self.changes += 1;
        let line = delete_refused(&gone.r#ref);
        self.answer(format!("DeleteTask {}", gone.r#ref), Some(Back::Deleted { task: Box::new(gone), at }), &line);
        Ok(())
    }

    pub(crate) fn write_move_project(&mut self, task: &str, project: &str, epic: Option<&str>) -> Result<(), String> {
        let at = self.tasks.iter().position(|t| t.id == task || t.r#ref == task).ok_or(NO_TASK)?;
        let was = self.tasks[at].clone();
        if was.project.as_option().is_some_and(|p| p.name == project) {
            return Err(SAME_PROJECT.into());
        }
        let n = self.tasks.iter().filter_map(|t| t.r#ref.strip_prefix(&format!("{project}-")).and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0) + 1;
        let made = moved_task(&was, project, &format!("{project}-{n}"), epic).ok_or(NO_TASK)?;
        self.tasks[at] = made.clone();
        self.changes += 1;
        let line = move_refused(&was.r#ref);
        let under = epic.map(|e| format!(" epic={e}")).unwrap_or_default();
        self.answer(format!("MoveTask {} to={project}{under}", was.r#ref), Some(Back::Task { was: Box::new(was), made: Box::new(made) }), &line);
        Ok(())
    }

    /// A deleted task back where it was, unless it's back already.
    pub(crate) fn put_back_deleted(&mut self, task: Task, at: usize) -> bool {
        if self.tasks.iter().any(|t| t.id == task.id) {
            return false;
        }
        let at = at.min(self.tasks.len());
        self.tasks.insert(at, task);
        self.changes += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn first_open(b: &FixtureBoard) -> Task {
        b.tasks("VEL").into_iter().find(|t| !closed(t)).expect("an open task")
    }

    fn outcome(t: &Task) -> Option<Value> {
        serde_json::to_value(t).ok()?.pointer("/work/outcome").cloned()
    }

    #[test]
    fn closing_as_not_needed_shows_it_closed_at_once_and_tells_core() {
        let mut b = FixtureBoard::new();
        let t = first_open(&b);
        b.close_task(&t.id, TaskClose::NotNeeded).unwrap();
        let now = b.tasks("VEL").into_iter().find(|x| x.id == t.id).unwrap();
        assert!(closed(&now));
        assert_eq!(outcome(&now), Some(json!("OUTCOME_NOT_PLANNED")));
        assert_eq!(b.acts(), [format!("TransitionTask {} to=done outcome=OUTCOME_NOT_PLANNED", t.r#ref)]);
        assert_eq!(b.close_task(&t.id, TaskClose::Done), Err(ALREADY_CLOSED.into()), "closed already");
    }

    #[test]
    fn a_duplicate_names_its_original() {
        let mut b = FixtureBoard::new();
        let open: Vec<Task> = b.tasks("VEL").into_iter().filter(|t| !closed(t)).collect();
        let (t, original) = (&open[0], &open[1]);
        b.close_task(&t.id, TaskClose::Duplicate(original.id.clone())).unwrap();
        let now = b.tasks("VEL").into_iter().find(|x| x.id == t.id).unwrap();
        assert_eq!(now.duplicate_of.as_option().map(|r| r.id.clone()), Some(original.id.clone()));
        assert_eq!(close_request("task_1", &TaskClose::Duplicate("task_2".into()))["duplicateOf"]["id"], "task_2");
        assert_eq!(closed_line("VEL-1", &TaskClose::Duplicate("task_2".into()), "VEL-2"), "VEL-1 closed: duplicate of VEL-2");
    }

    #[test]
    fn a_close_core_turns_down_reopens_it() {
        let mut b = FixtureBoard::new();
        let t = first_open(&b);
        b.refuse_writes(Some("it has open items under it"));
        b.close_task(&t.id, TaskClose::Done).unwrap();
        assert_eq!(b.take_refused(), [format!("Couldn't close {}: it has open items under it", t.r#ref)]);
        assert!(!closed(&b.tasks("VEL").into_iter().find(|x| x.id == t.id).unwrap()), "open again");
    }

    #[test]
    fn move_to_project_gives_it_a_ref_there_and_keeps_its_old_one() {
        let mut b = FixtureBoard::new();
        let t = first_open(&b);
        let other = b.projects().into_iter().map(|p| p.key).find(|k| k != "VEL").expect("another project");
        assert_eq!(b.move_to_project(&t.id, "VEL", None), Err(SAME_PROJECT.into()));
        b.move_to_project(&t.id, &other, None).unwrap();
        assert!(b.tasks("VEL").iter().all(|x| x.id != t.id), "off VEL's board");
        let moved = b.tasks(&other).into_iter().find(|x| x.id == t.id).expect("on its new board");
        assert!(moved.r#ref.starts_with(&format!("{other}-")) && moved.past_refs.contains(&t.r#ref), "{} {:?}", moved.r#ref, moved.past_refs);
        assert_eq!(b.acts(), [format!("MoveTask {} to={other}", t.r#ref)]);
        assert_eq!(move_request("task_1", "GTM", Some("epic_2"), 3), json!({"task": {"id": "task_1"}, "to": {"name": "GTM"}, "epic": {"id": "epic_2"}, "revision": 3}));
    }

    #[test]
    fn delete_is_for_owners_and_a_refusal_brings_it_back() {
        let mut b = FixtureBoard::new();
        let t = first_open(&b);
        let n = b.tasks("VEL").len();
        b.workspace.role = pb::member::Role::ROLE_MEMBER;
        assert!(!b.can_delete_tasks());
        assert_eq!(b.delete_task(&t.id), Err(OWNERS_ONLY.into()));
        b.workspace.role = pb::member::Role::ROLE_OWNER;
        b.refuse_writes(Some("it has items under it"));
        b.delete_task(&t.id).unwrap();
        assert_eq!(b.tasks("VEL").len(), n - 1, "gone at once");
        assert_eq!(b.take_refused(), [format!("Couldn't delete {}: it has items under it", t.r#ref)]);
        assert_eq!(b.tasks("VEL").len(), n, "back");
        b.refuse_writes(None);
        b.delete_task(&t.id).unwrap();
        assert!(b.tasks("VEL").iter().all(|x| x.id != t.id));
        assert_eq!(b.acts().last().cloned(), Some(format!("DeleteTask {}", t.r#ref)));
    }
}
