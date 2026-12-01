//! A task's comments (VEL-86), as the Swift app's task card has them (ios/MessageBoard/Support/ProjectItem.swift): the
//! task's own thread is its comments. Before anyone has commented it has none, and opening the card posts nothing; the
//! first comment makes it (`DiscussTask {task}`, BoardV1+Projects.swift's `thread(of:)`), then goes in it as any post
//! does (`CreatePost`), as Swift's `startThread` sends them.
//!
//! The reply box sends to a thread, so a task with no thread yet is addressed as [`task_thread`] (`task:VEL-40`): a
//! post sent there makes the task's thread first (`Board::discuss_task`), then goes in it. Each board's `send` does
//! that, so the box needs nothing of its own.
//!
//! The fixture makes the thread as core does (ch_<n>, with no posts yet) and notes `DiscussTask VEL-40`; a refusal
//! (`create_refuse`, as a new thread's) comes back in core's words and nothing is posted.

use serde_json::json;

use crate::{FixtureBoard, Task, from};

/// What a task with no thread yet is addressed as, before its id or ref.
pub const TASK_THREAD: &str = "task:";

/// The address of a task's comments before its thread exists: `task:VEL-40`.
pub fn task_thread(task: &str) -> String {
    format!("{TASK_THREAD}{task}")
}

/// The task an address names (`task:VEL-40` → `VEL-40`); None for a thread's own id.
pub fn task_of(thread: &str) -> Option<&str> {
    thread.strip_prefix(TASK_THREAD).filter(|t| !t.is_empty())
}

/// The task's own thread, once it has one (`work.thread`).
pub fn thread_of(t: &Task) -> Option<String> {
    t.work.as_option().and_then(|w| w.channel.as_option()).map(|r| r.id.clone()).filter(|id| !id.is_empty())
}

/// Where a task's comments go: its thread, else the address that makes it (`task:<id>`).
pub fn comments_at(t: &Task) -> String {
    thread_of(t).unwrap_or_else(|| task_thread(&t.id))
}

/// The task with its thread set to `thread`, as core's answer to DiscussTask has it.
pub fn with_thread(t: &Task, thread: &str) -> Task {
    let mut v = serde_json::to_value(t).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        let work = o.entry("work").or_insert_with(|| json!({}));
        if let Some(w) = work.as_object_mut() {
            w.insert("channel".into(), json!({"id": thread}));
        }
    }
    from(v)
}

/// The card's Posts section's title, as TaskPosts.title: "Posts · 3", "Posts".
pub fn posts_title(n: usize) -> String {
    if n > 0 { format!("Posts · {n}") } else { "Posts".into() }
}

/// How many posts a card's Posts section shows: Swift's first page.
pub const POSTS_PAGE: usize = 10;

/// The fixture's task with comments (VEL-37, "Projects: board, task, Gantt"): its thread, outside every channel's list
/// as a task's own is in a fixture, and the comments in it.
pub const COMMENTED: (&str, &str) = ("VEL-37", "ch_30037");

impl FixtureBoard {
    /// VEL-37's thread with three comments, so a card with comments can be drawn (`COMMENTED`); every other task has
    /// none yet.
    pub(crate) fn with_task_comments(mut self) -> FixtureBoard {
        let (r, thread) = COMMENTED;
        let Some(at) = self.tasks.iter().position(|t| t.r#ref == r) else { return self };
        self.tasks[at] = with_thread(&self.tasks[at], thread);
        let said = [
            ("mem_2", "james", "2026-11-06T09:12:00Z", "The Gantt's bars should line up with the sprint lines, as Swift's do."),
            ("mem_20805", "velocity", "2026-11-06T09:20:00Z", "On it: sprint lines first, then **today's** line."),
            ("mem_2", "james", "2026-11-07T08:02:00Z", "Looks right now. Close it once the stills are in."),
        ];
        let posts: Vec<crate::Post> = said
            .iter()
            .enumerate()
            .map(|(i, (id, name, at, text))| {
                from(json!({"id": format!("post_3003{i}"), "channel": {"id": thread}, "author": {"id": id, "name": name},
                    "createdAt": at, "blocks": [{"id": format!("block_3003{i}"), "text": {"markdown": text}}]}))
            })
            .collect();
        self.posts.push((thread.to_string(), std::sync::Arc::new(posts)));
        self
    }

    /// ListPosts {task, elsewhere}: the posts that carry the task, outside its own thread, newest first, each with its
    /// thread's title; a page of them.
    pub(crate) fn posts_about(&self, task: &str) -> Option<Vec<(crate::Post, String)>> {
        let t = self.tasks.iter().find(|t| t.id == task || t.r#ref == task)?;
        let own = thread_of(t);
        let mut out: Vec<(crate::Post, String)> = self
            .posts
            .iter()
            .filter(|(th, _)| Some(th) != own.as_ref())
            .flat_map(|(th, ps)| ps.iter().map(move |p| (th, p)))
            .filter(|(_, p)| p.tasks.iter().any(|r| r.id == t.id || r.name == t.r#ref))
            .map(|(th, p)| {
                let title = self.channels.iter().find(|x| x.id == *th).map(crate::title).unwrap_or_else(|| th.clone());
                (p.clone(), title)
            })
            .collect();
        out.sort_by_key(|(p, _)| std::cmp::Reverse(p.created_at.as_option().map(|t| t.seconds).unwrap_or(0)));
        out.truncate(POSTS_PAGE);
        Some(out)
    }

    /// A task's description (`work.body`), as a test sets it (VEL-214).
    pub fn set_task_body(&mut self, task: &str, body: &str) {
        if let Some(at) = self.tasks.iter().position(|t| t.id == task || t.r#ref == task) {
            let mut v = serde_json::to_value(&self.tasks[at]).unwrap_or_default();
            v["work"]["body"] = json!(body);
            self.tasks[at] = from(v);
            self.changes += 1;
        }
    }

    /// How many posts core counts about a task (`work.post_count`), as a test sets it.
    pub fn set_post_count(&mut self, task: &str, n: i32) {
        if let Some(at) = self.tasks.iter().position(|t| t.id == task || t.r#ref == task) {
            let mut v = serde_json::to_value(&self.tasks[at]).unwrap_or_default();
            v["work"]["postCount"] = json!(n);
            self.tasks[at] = from(v);
            self.changes += 1;
        }
    }

    /// DiscussTask: the task's thread, made the first time (no posts in it yet), as core answers.
    pub(crate) fn discuss(&mut self, task: &str) -> Result<String, String> {
        let at = self.tasks.iter().position(|t| t.id == task || t.r#ref == task).ok_or_else(|| format!("no task {task}"))?;
        if let Some(t) = thread_of(&self.tasks[at]) {
            return Ok(t);
        }
        if let Some(why) = &self.create_refuse {
            return Err(why.clone());
        }
        let id = format!("ch_{}", 40_000 + self.made_id());
        self.tasks[at] = with_thread(&self.tasks[at], &id);
        self.posts.push((id.clone(), std::sync::Arc::new(vec![])));
        self.writes.acts.push(format!("DiscussTask {}", self.tasks[at].r#ref));
        self.changes += 1;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, FixtureBoard, Outgoing};

    fn task(b: &FixtureBoard, r: &str) -> Task {
        b.tasks("VEL").into_iter().find(|t| t.r#ref == r).expect("the fixture's task")
    }

    fn words(b: &FixtureBoard, thread: &str) -> Vec<String> {
        b.posts(thread)
            .iter()
            .flat_map(|p| p.blocks.iter())
            .filter_map(|b| match &b.family {
                Some(crate::types::pointman::v1::__buffa::oneof::block::Family::Text(t)) => Some(t.markdown.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_address_names_its_task_and_a_thread_id_names_none() {
        assert_eq!(task_thread("VEL-40"), "task:VEL-40");
        assert_eq!(task_of("task:VEL-40"), Some("VEL-40"));
        assert_eq!(task_of("task:task_1840"), Some("task_1840"));
        assert_eq!(task_of("ch_43983"), None);
        assert_eq!(task_of("task:"), None, "no task named");
    }

    /// The first comment makes the task's thread (DiscussTask), then goes in it; the next goes straight there, and
    /// opening the card made nothing.
    #[test]
    fn the_first_comment_makes_the_tasks_thread_and_goes_in_it() {
        let mut b = FixtureBoard::new();
        let t = task(&b, "VEL-40");
        assert_eq!(thread_of(&t), None, "no comments yet");
        let at = comments_at(&t);
        assert_eq!(at, format!("task:{}", t.id));
        assert!(b.posts(&at).is_empty());
        assert!(b.writes.acts.is_empty(), "opening it posts nothing");
        let sent = b.send(&at, Outgoing { text: "On it".into(), ..Default::default() }).expect("sent");
        let thread = thread_of(&task(&b, "VEL-40")).expect("its thread now");
        assert_eq!(sent.channel.as_option().map(|r| r.id.clone()), Some(thread.clone()));
        assert_eq!(words(&b, &thread), ["On it"]);
        assert_eq!(b.writes.acts, ["DiscussTask VEL-40"]);
        // its address now is the thread, and a second comment makes no other
        assert_eq!(comments_at(&task(&b, "VEL-40")), thread);
        b.send(&thread, Outgoing { text: "Done".into(), ..Default::default() }).unwrap();
        b.send(&task_thread("VEL-40"), Outgoing { text: "Again".into(), ..Default::default() }).unwrap();
        assert_eq!(words(&b, &thread), ["On it", "Done", "Again"]);
        assert_eq!(b.writes.acts, ["DiscussTask VEL-40"], "one thread");
    }

    /// VEL-37 has three comments in its thread; asking for its thread makes none.
    #[test]
    fn the_fixtures_commented_task_has_its_thread_and_comments() {
        let mut b = FixtureBoard::new();
        let (r, thread) = COMMENTED;
        assert_eq!(thread_of(&task(&b, r)).as_deref(), Some(thread));
        assert_eq!(words(&b, thread).len(), 3);
        assert_eq!(b.discuss_task(r).as_deref(), Ok(thread));
        assert!(b.writes.acts.is_empty());
        assert!(!b.channels().iter().any(|c| c.id == thread), "not in your list");
    }

    /// The posts about a task elsewhere: those that carry it, in any thread but its own, newest first, with their
    /// threads' titles.
    #[test]
    fn a_tasks_posts_elsewhere_are_those_that_carry_it() {
        let mut b = FixtureBoard::new();
        assert_eq!(b.task_posts("VEL-40").map(|v| v.len()), Some(0));
        let (_, list) = b.posts.iter_mut().find(|(t, _)| t == "ch_30002").unwrap();
        let mut p = list[0].clone();
        p.tasks = vec![from(json!({"id": "task_1840", "name": "VEL-40"}))];
        std::sync::Arc::make_mut(list).push(p.clone());
        let got = b.task_posts("VEL-40").unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].0.id.as_str(), got[0].1.as_str()), (p.id.as_str(), "Spike results"));
        assert_eq!(b.task_posts("task_1840").unwrap().len(), 1, "by its id too");
        // its own thread's posts are its comments, not here
        let (_, thread) = COMMENTED;
        let (_, own) = b.posts.iter_mut().find(|(t, _)| t == thread).unwrap();
        let mut q = own[0].clone();
        q.tasks = vec![from(json!({"id": "task_1837", "name": "VEL-37"}))];
        std::sync::Arc::make_mut(own).push(q);
        assert_eq!(b.task_posts("VEL-37").unwrap().len(), 0);
        assert_eq!(b.task_posts("VEL-99"), None);
        assert_eq!((posts_title(0), posts_title(3)), ("Posts".to_string(), "Posts · 3".to_string()));
    }

    /// Core turning the thread down: its words come back, nothing's posted, and the task has no thread.
    #[test]
    fn a_refused_thread_posts_nothing() {
        let mut b = FixtureBoard::new();
        b.create_refuse = Some("not yours to discuss".into());
        let err = b.send("task:VEL-40", Outgoing { text: "On it".into(), ..Default::default() }).unwrap_err();
        assert_eq!(err.0, "not yours to discuss");
        assert_eq!(thread_of(&task(&b, "VEL-40")), None);
        assert!(b.writes.acts.is_empty());
        assert_eq!(b.discuss_task("VEL-99").unwrap_err(), "no task VEL-99");
    }
}
