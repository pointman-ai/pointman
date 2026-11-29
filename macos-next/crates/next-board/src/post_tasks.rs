//! Link to Task… on a post (VEL-101), as LinkTask.swift has it (MB-536): a post is given a task after it's written,
//! and the task's chip shows on it once core answers. The picker opens on core's suggestions for the post, best first,
//! each with why (SuggestTasks); typing searches the board's tasks. Unlink <ref> takes off a task the post was given,
//! but not one its words name: core refuses that, so the menu doesn't offer it (`unlinkable`).
//!
//! Plain data, tested alone; the fixture's answers are at the end.

use serde_json::{Value, json};

use crate::{Post, PostActivity, pb};

/// what a board that can't do it says
pub const NOT_HERE: &str = "This board can't link a post to a task";
/// a refusal's start: "Couldn't link to VEL-12: …", "Couldn't unlink VEL-12: …" (Swift's)
pub const LINK_REFUSED: &str = "Couldn't link to";
pub const UNLINK_REFUSED: &str = "Couldn't unlink";

/// A task core suggests for a post, with why ("linked in this channel", "matches 'relay'").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggestion {
    pub task: String,
    pub task_ref: String,
    pub title: String,
    pub why: String,
    pub score: f64,
}

/// What Swift says once it's done: "Linked to VEL-12", "Unlinked VEL-12".
pub fn linked_said(name: &str) -> String {
    format!("Linked to {name}")
}

pub fn unlinked_said(name: &str) -> String {
    format!("Unlinked {name}")
}

/// A task as a request names it: by its id (task_412), else by its ref (MB-12).
fn task_ref(task: &str) -> Value {
    if task.starts_with("task_") { json!({"id": task}) } else { json!({"name": task}) }
}

/// LinkPost's and UnlinkPost's body.
pub fn link_request(post: &str, task: &str) -> Value {
    json!({"post": {"id": post}, "task": task_ref(task)})
}

/// SuggestTasks' body: eight at most, as Swift's LinkTaskFinder asks.
pub fn suggest_request(post: &str) -> Value {
    json!({"post": {"id": post}, "limit": 8})
}

/// Core's suggestions, best first, each with its ref and title from the answer's `linked`.
pub fn suggestions(r: &pb::SuggestTasksResponse) -> Vec<Suggestion> {
    let summaries = r.linked.as_option().map(|l| l.tasks.clone()).unwrap_or_default();
    r.suggestions
        .iter()
        .filter_map(|s| {
            let t = s.task.as_option()?;
            let id = if t.id.is_empty() { t.name.clone() } else { t.id.clone() };
            let summary = summaries.iter().find(|x| x.id == id || (!t.name.is_empty() && x.r#ref == t.name));
            Some(Suggestion {
                task: id,
                task_ref: summary.map(|x| x.r#ref.clone()).filter(|r| !r.is_empty()).unwrap_or_else(|| t.name.clone()),
                title: summary.map(|x| x.title.clone()).unwrap_or_default(),
                why: s.why.clone(),
                score: s.score,
            })
        })
        .collect()
}

/// The task refs written in some words: a capital, capitals and digits, a dash and digits, as a word (VEL-12).
pub fn task_refs_in(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_uppercase() && (i == 0 || !word(chars[i - 1])) {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_uppercase() || chars[j].is_ascii_digit()) {
                j += 1;
            }
            if j < chars.len() && chars[j] == '-' {
                let mut k = j + 1;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                if k > j + 1 && (k == chars.len() || !word(chars[k])) {
                    out.push(chars[i..k].iter().collect());
                    i = k;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// The tasks a post was given (each with Unlink): its tasks that its words don't name, by core's marks on its words or
/// by a ref written in them (LinkTask.swift's `unlinkable`: hiding an Unlink that would work is fine, offering one that
/// core refuses isn't). Each as (id, ref).
pub fn unlinkable(post: &Post, activity: &[PostActivity]) -> Vec<(String, String)> {
    use pb::__buffa::oneof::block::Family;
    use pb::__buffa::oneof::object_ref::Kind;
    let mut named: Vec<String> = activity
        .iter()
        .filter(|a| a.post.as_option().is_some_and(|p| p.id == post.id))
        .flat_map(|a| a.refs.iter())
        .filter_map(|r| match r.object.as_option()?.kind.as_ref()? {
            Kind::Task(t) => Some([t.id.clone(), t.name.clone()]),
            _ => None,
        })
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
    for b in &post.blocks {
        if let Some(Family::Text(t)) = &b.family {
            named.extend(task_refs_in(&t.markdown));
        }
    }
    post.tasks
        .iter()
        .filter(|t| !named.contains(&t.id) && (t.name.is_empty() || !named.contains(&t.name)))
        .map(|t| (t.id.clone(), t.name.clone()))
        .collect()
}

/// The post with the task among its tasks (once only).
pub fn with_task(post: &Post, id: &str, task_ref: &str) -> Post {
    let mut p = post.clone();
    if !p.tasks.iter().any(|t| t.id == id || (!task_ref.is_empty() && t.name == task_ref)) {
        p.tasks.push(pb::TaskRef { id: id.into(), name: task_ref.into(), ..Default::default() });
    }
    p
}

/// The post without the task (by its id or ref).
pub fn without_task(post: &Post, task: &str) -> Post {
    let mut p = post.clone();
    p.tasks.retain(|t| t.id != task && t.name != task);
    p
}

// ---- the fixture's own: core's answers

impl crate::FixtureBoard {
    /// Three of the board's tasks the post hasn't, each saying why, as SuggestTasks would.
    pub(crate) fn fixture_suggestions(&self, post: &str) -> Option<Vec<Suggestion>> {
        use crate::Board;
        let p = self.post_anywhere(post)?;
        let mut out = vec![];
        for project in self.projects() {
            for t in self.tasks(&project.id) {
                if out.len() == 3 || p.tasks.iter().any(|x| x.id == t.id) {
                    continue;
                }
                let title = t.work.as_option().map(|w| w.title.clone()).unwrap_or_default();
                let why = if out.is_empty() { "linked in this channel" } else { "matches its words" };
                out.push(Suggestion { task: t.id.clone(), task_ref: t.r#ref.clone(), title, why: why.into(), score: 0.9 - out.len() as f64 * 0.2 });
            }
        }
        Some(out)
    }

    /// The task on the post: its ref and title from the board's tasks (a ref or an id it hasn't: refused, as core
    /// refuses a task it can't find).
    pub(crate) fn fixture_link(&mut self, post: &str, task: &str, on: bool) -> Result<(), String> {
        use crate::Board;
        let p = self.post_anywhere(post).ok_or("That post isn't here")?;
        let found = self.projects().iter().flat_map(|pr| self.tasks(&pr.id)).find(|t| t.id == task || t.r#ref == task);
        let now = match (on, found) {
            (true, Some(t)) => with_task(&p, &t.id, &t.r#ref),
            (true, None) => return Err(format!("{LINK_REFUSED} {task}: no such task")),
            (false, _) => without_task(&p, task),
        };
        self.each_post(|l| {
            if let Some(slot) = l.iter_mut().find(|x| x.id == post) {
                *slot = now.clone();
            }
        });
        self.answer(format!("{} {post} {task}", if on { "LinkPost" } else { "UnlinkPost" }), None, "");
        self.changes += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::from;

    /// A ref is a word: VEL-12 and MB-7 in words, not ABC-x, a-1, XVEL-12's inner VEL or a ref glued to more letters.
    #[test]
    fn task_refs_are_found_as_words() {
        assert_eq!(task_refs_in("VEL-12 is done, see MB-7. (VEL2-30)"), ["VEL-12", "MB-7", "VEL2-30"]);
        assert!(task_refs_in("ABC-x a-1 xVEL-12 VEL-12x").is_empty());
    }

    /// Unlink is offered only for a task the post was given: not one core marks in its words, nor one written there.
    #[test]
    fn unlink_leaves_out_the_tasks_its_words_name() {
        let post: Post = from(json!({"id": "post_1", "blocks": [{"id": "block_1", "text": {"markdown": "About MB-7 mostly"}}],
            "tasks": [{"id": "task_1", "name": "VEL-12"}, {"id": "task_2", "name": "MB-7"}, {"id": "task_3", "name": "VEL-9"}]}));
        let activity: Vec<PostActivity> = vec![from(json!({"post": {"id": "post_1"},
            "refs": [{"block": {"id": "block_1"}, "start": 0, "end": 5, "written": "VEL-9", "object": {"task": {"id": "task_3", "name": "VEL-9"}}}]}))];
        assert_eq!(unlinkable(&post, &activity), [("task_1".to_string(), "VEL-12".to_string())]);
    }

    /// Core's suggestions keep its order and say why; each takes its ref and title from the answer's linked tasks.
    #[test]
    fn suggestions_take_their_ref_and_title_from_linked() {
        let r: pb::SuggestTasksResponse = from(json!({"suggestions": [
            {"task": {"id": "task_5"}, "score": 0.8, "why": "linked in this channel"},
            {"task": {"id": "task_6"}, "score": 0.4, "why": "matches 'relay'"}],
            "linked": {"tasks": [{"id": "task_6", "ref": "VEL-6", "title": "Relay"}, {"id": "task_5", "ref": "VEL-5", "title": "Keys"}]}}));
        let s = suggestions(&r);
        assert_eq!(s.iter().map(|s| (s.task.as_str(), s.task_ref.as_str(), s.title.as_str(), s.why.as_str())).collect::<Vec<_>>(),
            [("task_5", "VEL-5", "Keys", "linked in this channel"), ("task_6", "VEL-6", "Relay", "matches 'relay'")]);
        assert_eq!(link_request("post_1", "VEL-5"), json!({"post": {"id": "post_1"}, "task": {"name": "VEL-5"}}));
        assert_eq!(link_request("post_1", "task_5"), json!({"post": {"id": "post_1"}, "task": {"id": "task_5"}}));
        assert_eq!((linked_said("VEL-5"), unlinked_said("VEL-5")), ("Linked to VEL-5".to_string(), "Unlinked VEL-5".to_string()));
    }

    /// The fixture: linked, its chip's task on the post (once, however often), then off again; a task it hasn't is
    /// refused in Swift's words.
    #[test]
    fn the_fixture_links_and_unlinks_a_posts_task() {
        use crate::Board;
        let mut b = crate::FixtureBoard::new();
        let (thread, post) = b.first_open_decision().unwrap();
        let s = b.fixture_suggestions(&post).unwrap();
        assert!(!s.is_empty() && s.len() <= 3, "{s:?}");
        let task = s[0].task.clone();
        b.fixture_link(&post, &task, true).unwrap();
        b.fixture_link(&post, &task, true).unwrap();
        let tasks = |b: &crate::FixtureBoard| b.posts(&thread).iter().find(|p| p.id == post).unwrap().tasks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(tasks(&b), std::slice::from_ref(&task), "once");
        assert_eq!(b.acts().last(), Some(&format!("LinkPost {post} {task}")));
        assert!(!b.fixture_suggestions(&post).unwrap().iter().any(|x| x.task == task), "not suggested once it has it");
        b.fixture_link(&post, &task, false).unwrap();
        assert!(tasks(&b).is_empty());
        assert_eq!(b.fixture_link(&post, "NOPE-1", true).unwrap_err(), "Couldn't link to NOPE-1: no such task");
    }
}
