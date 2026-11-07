//! The board's data, behind one trait. The app asks `Board` for what it draws; it never knows where it came from.
//!
//! `FixtureBoard` is today's: a made-up workspace around the real posts of two threads (fixtures/). The live one is
//! vel29-client's `pointman_client::Client` (`Client::new`, `call(method, req)`, `events(since)`, types as
//! `pointman_types::pb`) behind this same trait: its methods read a cache that a background task fills with
//! `call("ListChannels"…)`, `call("ListThreads"…)`, `call("ListPosts"…)` and keeps current from `events(since)`,
//! and `refresh()` asks it to reload. Every method is sync and cheap for that reason: a view never waits.
//! The types are the API's own (the pb ones, generated from proto/pointman/v1 by build.rs until
//! crates/pointman-types lands), so nothing is translated on the way in.

use serde_json::{Value, json};

pub mod types {
    include!(concat!(env!("OUT_DIR"), "/types.rs"));
}
/// The API's own types (generated from proto/pointman/v1 by build.rs; later `pointman_types::pb`).
pub use types::pointman::v1 as pb;
pub use pb::{Channel, ListPostsResponse, Pane, Post, Project, Task, Thread};
pub use pb::{GetWorkflowResponse, Workflow, WorkflowEvent, WorkflowGraph, WorkflowLayout, WorkflowRun, WorkflowSchema};

mod workflows;

/// What the sidebar's badges say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    /// Today's "waiting on you"
    pub today_waiting: u32,
    pub needs_you: u32,
    pub inbox_unread: u32,
}

/// A group of channels in the sidebar (yours, from the layout), in its order.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub channels: Vec<String>,
}

/// What views hold: one board, shared on the main thread.
pub type SharedBoard = std::rc::Rc<std::cell::RefCell<dyn Board>>;

pub fn fixture() -> SharedBoard {
    std::rc::Rc::new(std::cell::RefCell::new(FixtureBoard::new()))
}

pub trait Board {
    /// who you are, as posts say it
    fn me(&self) -> String;
    fn counts(&self) -> Counts;
    fn projects(&self) -> Vec<Project>;
    /// channels and DMs (`Channel.kind`), newest activity first
    fn channels(&self) -> Vec<Channel>;
    /// your groups, in the sidebar's order; a channel in none is listed after them
    fn groups(&self) -> Vec<Group>;
    fn threads(&self, channel: &str) -> Vec<Thread>;
    /// the Inbox: threads with something new for you
    fn inbox(&self) -> Vec<Thread>;
    /// Needs you: threads waiting on you
    fn needs_you(&self) -> Vec<Thread>;
    /// a project's tasks
    fn tasks(&self, project: &str) -> Vec<Task>;
    /// an extension's pane (Linear's board here), as the API describes it
    fn panes(&self) -> Vec<Pane>;
    /// a thread's posts, oldest first
    fn posts(&self, thread: &str) -> Vec<Post>;
    /// sends a reply; the post as the board has it
    fn reply(&mut self, thread: &str, text: &str) -> Option<Post>;
    /// marks a thread read
    fn read(&mut self, thread: &str);
    /// asks the data to reload (a live one asks core; the fixture has nothing to ask)
    fn refresh(&mut self) {}

    /// the workspace's workflows, not archived ones, by name (ListWorkflows)
    fn workflows(&self) -> Vec<Workflow>;
    /// a workflow by its name: its newest revision's file, its graph as core parsed it, and a draft's diff against the
    /// one that runs (GetWorkflow); None when there's none
    fn workflow(&self, name: &str) -> Option<GetWorkflowResponse>;
    /// where its nodes sit on the canvas (GetWorkflowLayout): a node with no place there is laid out by the app
    fn workflow_layout(&self, name: &str) -> Option<WorkflowLayout>;
    /// its runs, newest first: the last 50, each with its log, its event and its trace (ListWorkflowRuns)
    fn workflow_runs(&self, name: &str) -> Vec<WorkflowRun>;
    /// what its trigger saw, newest first: a week, the last 50, matched or not (ListWorkflowEvents)
    fn workflow_events(&self, name: &str) -> Vec<WorkflowEvent>;
    /// every kind of node with its ports, which a graph is drawn from (GetWorkflowSchema)
    fn workflow_schema(&self) -> WorkflowSchema;
}

pub struct FixtureBoard {
    channels: Vec<Channel>,
    groups: Vec<Group>,
    projects: Vec<Project>,
    threads: Vec<(String, Thread)>, // (channel id, thread)
    posts: Vec<(String, Vec<Post>)>,
    next_post: u64,
}

pub(crate) fn from<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("a fixture the API's types read")
}

const PLANNING: &str = include_str!("../fixtures/planning.json");
const UPDATES: &str = include_str!("../fixtures/updates.json");

fn posts_of(text: &str) -> Vec<Post> {
    serde_json::from_str::<ListPostsResponse>(text).expect("posts the API's types read").posts
}

impl FixtureBoard {
    pub fn new() -> FixtureBoard {
        let ch = |id: &str, name: &str, unread: i32, mentions: i32, threads: i32, at: &str| -> Channel {
            from(json!({"id": id, "kind": "KIND_CHANNEL", "name": name, "unread": unread, "mentions": mentions,
                        "threadCount": threads, "lastPostAt": at}))
        };
        let dm = |id: &str, with: &str, unread: i32, at: &str| -> Channel {
            from(json!({"id": id, "kind": "KIND_DM", "members": [{"id": format!("mem_{}", id.len()), "name": with}],
                        "unread": unread, "threadCount": 1, "lastPostAt": at}))
        };
        let channels = vec![
            ch("ch_2", "pm-velocity", 3, 1, 4, "2026-11-07T08:10:00Z"),
            ch("ch_1", "general", 0, 0, 2, "2026-11-06T17:00:00Z"),
            ch("ch_3", "pm-pointman", 1, 0, 3, "2026-11-07T07:00:00Z"),
            ch("ch_5", "random", 0, 0, 1, "2026-11-01T09:00:00Z"),
            ch("ch_4", "releases", 0, 0, 2, "2026-11-05T12:00:00Z"),
            dm("ch_10", "james-briggs", 2, "2026-11-07T06:30:00Z"),
            dm("ch_11", "airlane", 0, "2026-11-04T10:00:00Z"),
        ];
        let groups = vec![
            Group { name: "Work".into(), channels: vec!["ch_2".into(), "ch_3".into()] },
            Group { name: "Team".into(), channels: vec!["ch_1".into(), "ch_5".into()] },
        ];
        let projects: Vec<Project> = [("project_1", "VEL", "Velocity"), ("project_2", "MB", "Message Board"),
            ("project_3", "AGC", "Agent clients"), ("project_4", "GTM", "Go to market")]
            .iter()
            .map(|(id, key, title)| from(json!({"id": id, "key": key, "work": {"title": title}})))
            .collect();

        let mut threads: Vec<(String, Thread)> = vec![];
        let mut posts: Vec<(String, Vec<Post>)> = vec![];
        let mut add = |channel: &str, id: &str, title: &str, started_by: &str, unread: i32, mentions: i32, list: Vec<Post>| {
            let last = list.last().and_then(|p| p.created_at.as_option().map(|t| t.seconds)).unwrap_or(0);
            let preview = list.first().and_then(|p| p.blocks.first()).and_then(|b| match &b.family {
                Some(crate::types::pointman::v1::__buffa::oneof::block::Family::Text(t)) => Some(t.markdown.chars().take(90).collect::<String>()),
                _ => None,
            });
            threads.push((channel.to_string(), from(json!({
                "id": id, "channel": {"id": channel}, "title": title, "startedBy": {"id": "mem_2", "name": started_by},
                "createdAt": "2026-10-31T04:16:54Z", "replies": list.len().saturating_sub(1), "preview": preview,
                "unread": unread, "mentions": mentions, "lastPostAt": format!("{}", iso(last)),
            }))));
            posts.push((id.to_string(), list));
        };
        add("ch_2", "thr_28818", "Planning", "james", 2, 1, posts_of(PLANNING));
        add("ch_2", "thr_17421", "Updates", "velocity", 1, 0, posts_of(UPDATES));
        add("ch_2", "thr_30001", "VEL-29 shell: window and sidebar", "velocity", 0, 0, synth("velocity", &["Starting the GPUI shell.", "Sidebar and thread list first."]));
        add("ch_2", "thr_30002", "Spike results", "vel23", 0, 0, synth("vel23", &["Thread view in GPUI: 60 fps, IME works.", "Accessibility tree reads in agent-desktop."]));
        add("ch_3", "thr_31001", "Release 18", "airlane", 1, 0, synth("airlane", &["Release 18 is out.", "Notarised and live."]));
        add("ch_3", "thr_31002", "Node settings", "james", 0, 0, synth("james", &["Where do node settings live?"]));
        add("ch_3", "thr_31003", "Ideas", "james", 0, 0, synth("james", &["A second app beside today's."]));
        add("ch_1", "thr_32001", "Welcome", "james", 0, 0, synth("james", &["Welcome to the board."]));
        add("ch_1", "thr_32002", "Lunch", "james-briggs", 0, 0, synth("james-briggs", &["Anyone for lunch?"]));
        add("ch_5", "thr_33001", "Links", "james", 0, 0, synth("james", &["https://spacesheep.dev"]));
        add("ch_4", "thr_34001", "Release 17", "airlane", 0, 0, synth("airlane", &["Release 17."]));
        add("ch_4", "thr_34002", "Release 16", "airlane", 0, 0, synth("airlane", &["Release 16."]));
        add("ch_10", "thr_35001", "Direct", "james-briggs", 2, 1, synth("james-briggs", &["Can you look at the sidebar?", "Thanks."]));
        add("ch_11", "thr_36001", "Direct", "airlane", 0, 0, synth("airlane", &["Build is queued."]));
        FixtureBoard { channels, groups, projects, threads, posts, next_post: 99_000 }
    }
}

impl Default for FixtureBoard {
    fn default() -> Self {
        Self::new()
    }
}

pub fn iso(secs: i64) -> String {
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm), enough for a fixture's timestamps
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn synth(author: &str, texts: &[&str]) -> Vec<Post> {
    texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            from(json!({"id": format!("post_{}", 50_000 + i), "author": {"id": "mem_9", "name": author},
                        "createdAt": format!("2026-11-06T1{}:00:00Z", i % 10),
                        "blocks": [{"id": format!("block_{}", 60_000 + i), "text": {"markdown": t}}]}))
        })
        .collect()
}

impl Board for FixtureBoard {
    fn me(&self) -> String {
        "james".into()
    }

    fn counts(&self) -> Counts {
        let needs = self.needs_you().len() as u32;
        Counts { today_waiting: needs + 1, needs_you: needs, inbox_unread: self.inbox().iter().map(|t| t.unread.max(0) as u32).sum() }
    }

    fn projects(&self) -> Vec<Project> {
        self.projects.clone()
    }

    fn channels(&self) -> Vec<Channel> {
        self.channels.clone()
    }

    fn groups(&self) -> Vec<Group> {
        self.groups.clone()
    }

    fn threads(&self, channel: &str) -> Vec<Thread> {
        self.threads.iter().filter(|(c, _)| c == channel).map(|(_, t)| t.clone()).collect()
    }

    fn inbox(&self) -> Vec<Thread> {
        self.threads.iter().filter(|(_, t)| t.unread > 0).map(|(_, t)| t.clone()).collect()
    }

    fn needs_you(&self) -> Vec<Thread> {
        self.threads.iter().filter(|(_, t)| t.mentions > 0).map(|(_, t)| t.clone()).collect()
    }

    fn tasks(&self, project: &str) -> Vec<Task> {
        let key = self.projects.iter().find(|p| p.id == project || p.key == project).map(|p| p.key.clone()).unwrap_or_default();
        ["Window and sidebar", "Keys and menus", "Themes and zoom", "Accessibility tree"]
            .iter()
            .enumerate()
            .map(|(i, title)| from(json!({"id": format!("task_{}", 1860 + i), "ref": format!("{key}-{}", 29 + i),
                "project": {"key": key}, "work": {"title": title, "kind": "task"}})))
            .collect()
    }

    fn panes(&self) -> Vec<Pane> {
        vec![from(json!({"id": "pane_1", "open": "board", "title": "Linear", "state": "STATE_OPEN"}))]
    }

    fn posts(&self, thread: &str) -> Vec<Post> {
        self.posts.iter().find(|(t, _)| t == thread).map(|(_, p)| p.clone()).unwrap_or_default()
    }

    fn reply(&mut self, thread: &str, text: &str) -> Option<Post> {
        self.next_post += 1;
        let post: Post = from(json!({"id": format!("post_{}", self.next_post), "thread": {"id": thread},
            "author": {"id": "mem_2", "name": "james"}, "createdAt": "2026-11-07T09:00:00Z",
            "blocks": [{"id": format!("block_{}", self.next_post), "text": {"markdown": text}}]}));
        self.posts.iter_mut().find(|(t, _)| t == thread)?.1.push(post.clone());
        if let Some((_, t)) = self.threads.iter_mut().find(|(_, t)| t.id == thread) {
            t.replies += 1;
        }
        Some(post)
    }

    fn read(&mut self, thread: &str) {
        for (c, t) in self.threads.iter_mut() {
            if t.id == thread && (t.unread > 0 || t.mentions > 0) {
                let (u, m) = (t.unread, t.mentions);
                t.unread = 0;
                t.mentions = 0;
                if let Some(ch) = self.channels.iter_mut().find(|ch| ch.id == *c) {
                    ch.unread = (ch.unread - u.min(ch.unread)).max(0);
                    ch.mentions = (ch.mentions - m.min(ch.mentions)).max(0);
                }
            }
        }
    }

    fn workflows(&self) -> Vec<Workflow> {
        workflows::fixture().workflows.clone()
    }

    fn workflow(&self, name: &str) -> Option<GetWorkflowResponse> {
        workflows::fixture().details.get(name).cloned()
    }

    fn workflow_layout(&self, name: &str) -> Option<WorkflowLayout> {
        let f = workflows::fixture();
        f.layouts.get(name).cloned().or_else(|| f.details.contains_key(name).then(WorkflowLayout::default))
    }

    fn workflow_runs(&self, name: &str) -> Vec<WorkflowRun> {
        workflows::fixture().runs.get(name).cloned().unwrap_or_default()
    }

    fn workflow_events(&self, name: &str) -> Vec<WorkflowEvent> {
        workflows::fixture().events.get(name).cloned().unwrap_or_default()
    }

    fn workflow_schema(&self) -> WorkflowSchema {
        workflows::fixture().schema.clone()
    }
}

/// A channel's name as the sidebar says it: its name, or a DM's members.
/// "2026-11-07 08:10", for a post's header
pub fn when(secs: i64) -> String {
    iso(secs)[..16].replace('T', " ")
}

/// Where a fixture's image files are (fixtures/img/file_<id>.png, as the spike had them).
pub fn fixture_image(file_id: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/img").join(format!("{file_id}.png"))
}

pub fn title(c: &Channel) -> String {
    match c.name.as_deref() {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => {
            let names: Vec<String> = c.members.iter().map(|m| m.name.clone()).collect();
            if names.is_empty() { c.id.clone() } else { names.join(", ") }
        }
    }
}

pub fn is_dm(c: &Channel) -> bool {
    c.kind.to_i32() == 2
}

/// A post's text, for a row and the accessibility tree: its text blocks, and a word for the others.
pub fn post_text(p: &Post) -> String {
    use crate::types::pointman::v1::__buffa::oneof::block::Family as F;
    p.blocks
        .iter()
        .map(|b| match &b.family {
            Some(F::Text(t)) => t.markdown.clone(),
            Some(F::Files(_)) => "[image]".into(),
            Some(F::Spawn(_)) => "[spawn]".into(),
            Some(F::Chart(_)) => "[chart]".into(),
            Some(F::Ask(_)) => "[ask]".into(),
            Some(_) => "[block]".into(),
            None => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_reads_through_the_api_types() {
        let b = FixtureBoard::new();
        assert_eq!(b.channels().len(), 7);
        assert_eq!(b.channels().iter().filter(|c| is_dm(c)).count(), 2);
        assert_eq!(title(&b.channels()[0]), "pm-velocity");
        let dm = b.channels().into_iter().find(is_dm).unwrap();
        assert_eq!(title(&dm), "james-briggs");
        assert_eq!(b.projects().len(), 4);
        assert_eq!(b.projects()[0].key, "VEL");
        assert_eq!(b.projects()[0].work.as_option().unwrap().title, "Velocity");
        let t = b.threads("ch_2");
        assert_eq!(t.len(), 4);
        assert_eq!(t[0].title, "Planning");
        assert!(b.posts("thr_28818").len() > 50, "the real planning thread");
        assert!(b.posts("thr_17421").len() > 20);
        let tasks = b.tasks("VEL");
        assert_eq!(tasks.len(), 4);
        assert_eq!(tasks[0].r#ref, "VEL-29");
        assert_eq!(b.panes()[0].title.as_deref(), Some("Linear"));
    }

    #[test]
    fn counts_and_reading() {
        let mut b = FixtureBoard::new();
        let before = b.counts();
        assert!(before.inbox_unread > 0 && before.needs_you > 0);
        b.read("thr_28818");
        let after = b.counts();
        assert_eq!(after.needs_you, before.needs_you - 1);
        assert_eq!(after.inbox_unread, before.inbox_unread - 2);
        let ch = b.channels().into_iter().find(|c| c.id == "ch_2").unwrap();
        assert_eq!(ch.mentions, 0);
    }

    #[test]
    fn replying_adds_a_post() {
        let mut b = FixtureBoard::new();
        let n = b.posts("thr_30001").len();
        let p = b.reply("thr_30001", "hello").unwrap();
        assert_eq!(post_text(&p), "hello");
        assert_eq!(b.posts("thr_30001").len(), n + 1);
        assert!(b.reply("thr_nope", "x").is_none());
    }

    #[test]
    fn the_workflows_read_through_the_api_types() {
        use crate::types::pointman::v1::{WorkflowTriggerKind, workflow_run::State};
        let b = FixtureBoard::new();
        let all = b.workflows();
        assert_eq!(all.len(), 14);
        let cve = all.iter().find(|w| w.name == "cve-scan-fix").unwrap();
        assert_eq!(cve.trigger.as_known(), Some(WorkflowTriggerKind::WORKFLOW_TRIGGER_KIND_SCHEDULE));
        assert_eq!(cve.last_run.as_ref().and_then(|s| s.as_known()), Some(State::STATE_FAILED));
        assert_eq!(cve.switched_on_by.as_option().unwrap().name, "james");
        let gtm = all.iter().find(|w| w.name == "gtm-traffic-refresh").unwrap();
        assert_eq!((gtm.revision, gtm.live_revision), (14, Some(13)), "a draft waits");
        let manual = all.iter().find(|w| w.name == "release-core").unwrap();
        assert_eq!(manual.manual.as_option().unwrap().inputs.len(), 2);

        let got = b.workflow("cve-scan-fix").unwrap();
        let graph = got.graph.as_option().unwrap();
        assert_eq!(graph.nodes.len(), 13);
        assert_eq!(graph.wires.iter().filter(|w| w.derived).count(), 7);
        assert!(graph.nodes[1].with.as_option().is_some_and(|w| !w.fields.is_empty()), "a node's literals");
        assert!(b.workflow("release-apps").is_none(), "a list row only");

        let runs = b.workflow_runs("cve-scan-fix");
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].state.as_known(), Some(State::STATE_FAILED));
        assert!(runs[0].error.as_deref().unwrap().contains("mac-m4"));
        assert_eq!(runs[3].log[2].did.as_deref(), Some("posted post 39568"));
        let carried = runs[3].wires.iter().find(|w| w.wire.as_option().unwrap().from == "say.post").unwrap();
        assert!(carried.value.as_option().is_some(), "a data wire's value");
        assert!(runs[3].wires[0].value.as_option().is_none(), "a run-order wire has none");
        let waiting = &b.workflow_runs("release-push-checks")[0];
        assert_eq!(waiting.waiting.as_option().unwrap().step, "checks");

        let events = b.workflow_events("release-push-checks");
        assert_eq!(events.len(), 5);
        assert!(!events[0].matched && events[2].matched);
        assert_eq!(events[2].run.as_option().unwrap().id, "flowrun_421");

        assert_eq!(b.workflow_layout("keys-smoke-daily").unwrap().nodes.len(), 1);
        assert_eq!(b.workflow_layout("canary").unwrap().nodes.len(), 0, "none placed: the app lays it out");
        let schema = b.workflow_schema();
        assert_eq!(schema.nodes.len(), 20);
        assert!(schema.nodes.iter().find(|k| k.kind == "field").unwrap().pure);
    }

    #[test]
    fn timestamps() {
        assert_eq!(when(1_793_000_000), "2026-10-26 07:33");
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_793_000_000), "2026-10-26T07:33:20Z");
    }
}
