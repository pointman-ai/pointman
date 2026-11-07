//! Task writes (VEL-46): moving a task to a state (`TransitionTask {task, to}`), taking that move back (`UndoMove
//! {move}`), and moving one end of a task's or an epic's plan (`UpdateTask` / `UpdateEpic` with `changes.work.start`
//! or `.target`, the update mask naming it, and the revision it was read at), as the Swift app sends them
//! (ios/MessageBoard/Support/Projects.swift's `move`, `undo` and `replan`; BoardV1+Projects.swift). Each shows at once
//! and core is told after: one core turns down is put back unless it's been changed since, and its line ("Couldn't
//! move VEL-40: …", core's words) waits in `take_refused`, as writes.rs's do.
//!
//! The fixture applies each at once and notes what it asked of core (`acts`): `TransitionTask VEL-40 to=Done`,
//! `UndoMove VEL-40 to=Todo`, `UpdateTask VEL-37 work.target=2026-11-15 revision=1`, `UpdateEpic VEL-E2 work.start=none
//! revision=1`.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::writes::Back;
use crate::{FixtureBoard, STATES, Task, from};

/// Which end of a plan: `work.start` or `work.target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanEnd {
    Start,
    Target,
}

impl PlanEnd {
    /// the field's name in `work`, and in the update mask after `work.`
    pub fn field(self) -> &'static str {
        match self {
            PlanEnd::Start => "start",
            PlanEnd::Target => "target",
        }
    }
}

/// A day as `google.type.Date` has it: year, month, day.
pub type Ymd = (i32, u32, u32);

/// What core's 409 on a stale revision says, in Swift's words (BoardV1.replan).
pub const CHANGED_SINCE: &str = "Someone changed it just now. Try again.";

/// "2026-11-15", or "none" for a cleared end.
pub fn day_text(day: Option<Ymd>) -> String {
    day.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")).unwrap_or_else(|| "none".into())
}

/// `google.type.Date`'s JSON for a day.
pub fn date_json((y, m, d): Ymd) -> Value {
    json!({"year": y, "month": m, "day": d})
}

/// A task with its state moved to `state` (of `category`), as core's answer has it: closed now when it's done, started
/// now when work begins, its revision one on.
pub fn moved(t: &Task, state: &str, category: &str, now: &str) -> Option<Task> {
    let mut v = serde_json::to_value(t).ok()?;
    let work = v.as_object_mut()?.entry("work").or_insert_with(|| json!({}));
    let w = work.as_object_mut()?;
    w.insert("state".into(), json!({"kind": "task", "name": state, "category": category}));
    match category {
        "CATEGORY_DONE" => {
            w.insert("closedAt".into(), json!(now));
            w.entry("startedAt").or_insert(json!(now));
        }
        "CATEGORY_ACTIVE" | "CATEGORY_REVIEW" => {
            w.remove("closedAt");
            w.entry("startedAt").or_insert(json!(now));
        }
        _ => {
            w.remove("closedAt");
        }
    }
    let rev = w.get("revision").and_then(|r| r.as_i64()).unwrap_or(0) + 1;
    w.insert("revision".into(), json!(rev));
    Some(from(v))
}

/// A task or an epic with one end of its plan at `day` (None: cleared), as core's answer has it: its revision one on.
/// None when that end is there already.
pub fn replanned<T: Serialize + DeserializeOwned>(item: &T, end: PlanEnd, day: Option<Ymd>) -> Option<T> {
    let mut v = serde_json::to_value(item).ok()?;
    let work = v.as_object_mut()?.entry("work").or_insert_with(|| json!({}));
    let w = work.as_object_mut()?;
    let want = day.map(date_json);
    if w.get(end.field()) == want.as_ref() {
        return None;
    }
    match want {
        Some(d) => w.insert(end.field().into(), d),
        None => w.remove(end.field()),
    };
    let rev = w.get("revision").and_then(|r| r.as_i64()).unwrap_or(0) + 1;
    w.insert("revision".into(), json!(rev));
    Some(from(v))
}

/// The revision an item was read at (`work.revision`).
pub fn revision<T: Serialize>(item: &T) -> i64 {
    serde_json::to_value(item).ok().and_then(|v| v.pointer("/work/revision").and_then(|r| r.as_i64())).unwrap_or(0)
}

/// The line for a replan core turned down: "Couldn't move VEL-37's target".
pub fn replan_line(r#ref: &str, end: PlanEnd) -> String {
    format!("Couldn't move {}'s {}", r#ref, end.field())
}

impl FixtureBoard {
    /// A move (or, `undo`, a move taken back) to a state by name: at once, core told after.
    pub(crate) fn write_move(&mut self, task: &str, state: &str, undo: bool) -> Option<Task> {
        let (_, category) = STATES.iter().find(|(n, _)| *n == state)?;
        let at = self.tasks.iter().position(|t| t.id == task || t.r#ref == task)?;
        let was = self.tasks[at].clone();
        let made = moved(&was, state, category, "2026-11-07T09:00:00Z")?;
        self.tasks[at] = made.clone();
        self.changes += 1;
        let r = was.r#ref.clone();
        let (act, line) = if undo {
            (format!("UndoMove {r} to={state}"), format!("Couldn't undo {r}'s move"))
        } else {
            (format!("TransitionTask {r} to={state}"), format!("Couldn't move {r}"))
        };
        self.answer(act, Some(Back::Task { was: Box::new(was), made: Box::new(made.clone()) }), &line);
        Some(made)
    }

    /// One end of a task's or an epic's plan to a day: at once, core told after (at the revision it was read at).
    pub(crate) fn write_replan(&mut self, item: &str, end: PlanEnd, day: Option<Ymd>) -> Result<(), String> {
        let field = format!("work.{}={}", end.field(), day_text(day));
        if let Some(at) = self.tasks.iter().position(|t| t.id == item || t.r#ref == item) {
            let was = self.tasks[at].clone();
            let Some(made) = replanned(&was, end, day) else { return Ok(()) };
            self.tasks[at] = made.clone();
            self.changes += 1;
            let act = format!("UpdateTask {} {field} revision={}", was.r#ref, revision(&was));
            let line = replan_line(&was.r#ref, end);
            self.answer(act, Some(Back::Task { was: Box::new(was), made: Box::new(made) }), &line);
            return Ok(());
        }
        if let Some(at) = self.epics.iter().position(|e| e.id == item || e.r#ref == item) {
            let was = self.epics[at].clone();
            let Some(made) = replanned(&was, end, day) else { return Ok(()) };
            self.epics[at] = made.clone();
            self.changes += 1;
            let act = format!("UpdateEpic {} {field} revision={}", was.r#ref, revision(&was));
            let line = replan_line(&was.r#ref, end);
            self.answer(act, Some(Back::Epic { was: Box::new(was), made: Box::new(made) }), &line);
            return Ok(());
        }
        Err("That isn't on this board".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Board;

    fn task(b: &FixtureBoard, r: &str) -> Task {
        b.tasks("VEL").into_iter().find(|t| t.r#ref == r).unwrap()
    }

    fn state(t: &Task) -> String {
        t.work.as_option().and_then(|w| w.state.as_option()).map(|s| s.name.clone()).unwrap_or_default()
    }

    fn target(t: &Task) -> Option<(i32, i32, i32)> {
        t.work.as_option().and_then(|w| w.target.as_option()).map(|d| (d.year, d.month, d.day))
    }

    #[test]
    fn a_move_shows_at_once_core_hears_it_and_a_refusal_puts_it_back_with_why() {
        let mut b = FixtureBoard::new();
        let before = b.version();
        let t = b.move_task("VEL-40", "In progress").unwrap();
        assert_eq!(state(&t), "In progress");
        assert_eq!(state(&task(&b, "VEL-40")), "In progress", "at once");
        assert!(b.version() > before, "the screens draw it again");
        assert_eq!(b.acts(), ["TransitionTask VEL-40 to=In progress"]);
        assert!(b.take_refused().is_empty(), "core took it");
        // core says no: shown at once all the same, put back at the next look, why said once
        b.refuse_writes(Some("not yours to move"));
        b.move_task("VEL-40", "Done").unwrap();
        assert_eq!(state(&task(&b, "VEL-40")), "Done");
        assert_eq!(b.take_refused(), ["Couldn't move VEL-40: not yours to move"]);
        assert_eq!(state(&task(&b, "VEL-40")), "In progress", "put back as it was");
        assert!(b.take_refused().is_empty(), "said once");
    }

    #[test]
    fn two_moves_turned_down_go_back_to_where_the_first_began() {
        let mut b = FixtureBoard::new();
        let was = state(&task(&b, "VEL-40"));
        b.refuse_writes(Some("offline"));
        b.move_task("VEL-40", "In progress").unwrap();
        b.move_task("VEL-40", "Done").unwrap();
        assert_eq!(b.take_refused(), ["Couldn't move VEL-40: offline", "Couldn't move VEL-40: offline"]);
        assert_eq!(state(&task(&b, "VEL-40")), was, "the second put back, then the first");
    }

    #[test]
    fn an_undo_is_core_taking_the_move_back() {
        let mut b = FixtureBoard::new();
        let was = state(&task(&b, "VEL-40"));
        b.move_task("VEL-40", "Done").unwrap();
        b.undo_move("VEL-40", &was).unwrap();
        assert_eq!(state(&task(&b, "VEL-40")), was);
        assert_eq!(b.acts(), ["TransitionTask VEL-40 to=Done".to_string(), format!("UndoMove VEL-40 to={was}")]);
        b.refuse_writes(Some("moved since"));
        b.move_task("VEL-40", "Done").unwrap();
        b.refuse_writes(None);
        b.take_refused();
        b.move_task("VEL-40", "Done").unwrap();
        b.refuse_writes(Some("moved since"));
        b.undo_move("VEL-40", &was).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't undo VEL-40's move: moved since"]);
        assert_eq!(state(&task(&b, "VEL-40")), "Done", "the undo put back: still done");
    }

    #[test]
    fn a_replan_moves_one_end_at_the_revision_it_was_read_at_and_a_refusal_puts_it_back() {
        let mut b = FixtureBoard::new();
        let t = task(&b, "VEL-37");
        assert_eq!(target(&t), Some((2026, 11, 13)));
        let rev = revision(&t);
        b.replan("VEL-37", PlanEnd::Target, Some((2026, 11, 15))).unwrap();
        let now = task(&b, "VEL-37");
        assert_eq!(target(&now), Some((2026, 11, 15)), "at once");
        assert_eq!(revision(&now), rev + 1, "as core's answer has it");
        assert_eq!(b.acts(), [format!("UpdateTask VEL-37 work.target=2026-11-15 revision={rev}")]);
        // the same day again: nothing to ask
        b.replan("VEL-37", PlanEnd::Target, Some((2026, 11, 15))).unwrap();
        assert_eq!(b.acts().len(), 1);
        // cleared, and turned down: put back
        b.refuse_writes(Some(CHANGED_SINCE));
        b.replan("VEL-37", PlanEnd::Target, None).unwrap();
        assert_eq!(target(&task(&b, "VEL-37")), None);
        assert_eq!(b.acts()[1], format!("UpdateTask VEL-37 work.target=none revision={}", rev + 1));
        assert_eq!(b.take_refused(), [format!("Couldn't move VEL-37's target: {CHANGED_SINCE}")]);
        assert_eq!(target(&task(&b, "VEL-37")), Some((2026, 11, 15)), "back as it was");
    }

    #[test]
    fn a_refusal_of_one_changed_since_is_moot() {
        let mut b = FixtureBoard::new();
        b.refuse_writes(Some("offline"));
        b.replan("VEL-37", PlanEnd::Start, Some((2026, 11, 9))).unwrap();
        // changed again before the refusal's look, by a write core takes
        b.refuse_writes(None);
        b.replan("VEL-37", PlanEnd::Start, Some((2026, 11, 10))).unwrap();
        assert!(b.take_refused().is_empty(), "nothing to put back, nothing to say");
        let start = task(&b, "VEL-37").work.as_option().and_then(|w| w.start.as_option()).map(|d| (d.year, d.month, d.day));
        assert_eq!(start, Some((2026, 11, 10)));
    }

    #[test]
    fn an_epics_plan_moves_too() {
        let mut b = FixtureBoard::new();
        let e = b.epics("VEL")[0].clone();
        b.replan(&e.id, PlanEnd::Start, Some((2026, 11, 3))).unwrap();
        let now = b.epics("VEL")[0].clone();
        let start = now.work.as_option().and_then(|w| w.start.as_option()).map(|d| (d.year, d.month, d.day));
        assert_eq!(start, Some((2026, 11, 3)));
        assert!(b.acts()[0].starts_with(&format!("UpdateEpic {} work.start=2026-11-03 revision=", e.r#ref)), "{:?}", b.acts());
        assert_eq!(b.replan("VEL-999", PlanEnd::Start, None), Err("That isn't on this board".into()));
    }
}
