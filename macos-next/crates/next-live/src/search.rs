//! Searching the board (VEL-67): SearchPosts `{query, limit: 60}`, as the Swift Mac app asks it, read as its
//! V1Models.search reads the answer. One channel's posts are asked for with `channel`, its id: the words' `in:#name`
//! is Next's own way to write it (core reads no `in:`, since names repeat), taken out of what's sent ([`placed`]). Asked on the posts' loader, as a person waits on it. The last few searches are
//! kept by their words, so going back to earlier words shows their answer at once while it's asked again; a search
//! that fails keeps the answer it had. SearchPosts is one of the reads a read-only Next makes (pointman-client's
//! READS: it notes which tasks it showed you, for search's ranking, and changes nothing anyone sees).

use std::collections::VecDeque;

use pointman_client::Client;
use serde_json::json;

use next_board::{Channel, ListLoad, SEARCH_LIMIT, SearchFile, SearchPost, SearchResults, SearchTask, SearchThread, pb, post_text};

use crate::{Shared, call_as, failed};

/// How many searches are kept, the newest asked last.
pub(crate) const KEPT: usize = 8;

/// The most a query sends (core's SearchPostsRequest: 1 to 500 characters).
const MOST_CHARS: usize = 500;

/// The searches asked here, oldest first: their words, their last answer, how far the newest ask has got.
#[derive(Default)]
pub(crate) struct Searches {
    kept: VecDeque<(String, Option<SearchResults>, ListLoad)>,
}

impl Searches {
    /// Asked (again): Loading, its last answer kept, and it's the newest; the oldest goes past [`KEPT`].
    pub(crate) fn asked(&mut self, query: &str) {
        let had = self.kept.iter().position(|(q, ..)| q == query).and_then(|i| self.kept.remove(i)).and_then(|(_, r, _)| r);
        self.kept.push_back((query.to_string(), had, ListLoad::Loading));
        while self.kept.len() > KEPT {
            self.kept.pop_front();
        }
    }

    /// Core's answer, or why it failed (the last answer stays). Words no longer kept are let go.
    pub(crate) fn answered(&mut self, query: &str, got: Result<SearchResults, ListLoad>) {
        let Some((_, results, load)) = self.kept.iter_mut().find(|(q, ..)| q == query) else { return };
        match got {
            Ok(r) => {
                *results = Some(r);
                *load = ListLoad::Loaded;
            }
            Err(f) => *load = f,
        }
    }

    pub(crate) fn results(&self, query: &str) -> Option<SearchResults> {
        self.kept.iter().find(|(q, ..)| q == query).and_then(|(_, r, _)| r.clone())
    }

    /// Loading until it's asked and answered.
    pub(crate) fn load(&self, query: &str) -> ListLoad {
        self.kept.iter().find(|(q, ..)| q == query).map_or(ListLoad::Loading, |(_, _, l)| l.clone())
    }
}

/// What a query sends: trimmed, at most [`MOST_CHARS`]; None when there's nothing to search for.
pub(crate) fn sent(query: &str) -> Option<String> {
    let q: String = query.trim().chars().take(MOST_CHARS).collect();
    (!q.trim().is_empty()).then(|| q.trim_end().to_string())
}

/// Where a query's `in:` says to look: one of your channels, a name none of them has, or everywhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum In {
    Everywhere,
    Channel(String),
    Unknown,
}

/// A query's words without its `in:` filters, and the channel the last of them names (`in:#ops`, `in:"Release 18"`,
/// `in:ch_40`), as the app's search bar writes one. A name several of your channels have is the first of them in
/// `channels` (the one with the newest post: the list comes newest first).
pub(crate) fn placed(query: &str, channels: &[Channel]) -> (String, In) {
    let mut words = String::new();
    let mut named: Option<String> = None;
    let mut at = 0;
    let mut word_start = true;
    while let Some(c) = query[at..].chars().next() {
        if word_start && query[at..].get(..3).is_some_and(|k| k.eq_ignore_ascii_case("in:")) {
            let rest = &query[at + 3..];
            let len = match rest.strip_prefix('"').and_then(|r| r.find('"')) {
                Some(close) => close + 2,
                None => rest.find(char::is_whitespace).unwrap_or(rest.len()),
            };
            if len > 0 {
                named = Some(rest[..len].trim_matches('"').trim_start_matches('#').to_string());
                at += 3 + len;
                word_start = false;
                continue;
            }
        }
        word_start = c.is_whitespace();
        words.push(c);
        at += c.len_utf8();
    }
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let place = match named {
        None => In::Everywhere,
        Some(n) => channels
            .iter()
            .find(|c| c.id == n || c.name.as_deref().is_some_and(|name| name.eq_ignore_ascii_case(&n)))
            .map_or(In::Unknown, |c| In::Channel(c.id.clone())),
    };
    (words, place)
}

/// Asks core, and keeps the answer under the words as they were asked. A failure is the search's own (shown on its
/// screen), not the board's: it's said in the log and in the search's load. A channel none of yours is named for
/// finds nothing, without asking.
pub(crate) fn search_of(shared: &Shared, client: &Client, query: &str) -> Result<(), String> {
    let channels = shared.state.lock().unwrap().channels.clone();
    let (words, place) = placed(query, &channels);
    let Some(q) = sent(&words) else { return Ok(()) };
    let mut ask = json!({"query": q, "limit": SEARCH_LIMIT});
    let got = match &place {
        In::Unknown => Ok(SearchResults::default()),
        place => {
            if let In::Channel(id) = place {
                ask["channel"] = json!({"id": id});
            }
            match call_as::<pb::SearchPostsResponse>(client, "SearchPosts", ask) {
                Ok(got) => Ok(results_of(&got)),
                Err(e) => {
                    eprintln!("pointman-next: searching for {q:?}: {e}");
                    Err(failed(&e))
                }
            }
        }
    };
    shared.state.lock().unwrap().searches.answered(query, got);
    Ok(())
}

/// Core's answer as V1Models.search reads it: posts best first, each by its author in `linked.members`; the channels
/// they're in, each with its matching posts (a [`SearchThread`] holds a channel: its `title` is the channel's name, a
/// DM's its people, and its `channel` is empty, there being nothing above a channel); files and tasks by their
/// summaries in `linked` (an item that isn't a task, an epic, is dropped, as Swift's `linked.task`).
pub(crate) fn results_of(got: &pb::SearchPostsResponse) -> SearchResults {
    let linked = got.linked.as_option();
    let members = linked.map_or(&[][..], |l| l.members.as_slice());
    let posts: Vec<SearchPost> = got
        .posts
        .iter()
        .map(|p| {
            let by = p.author.as_option();
            let m = by.and_then(|a| members.iter().find(|m| !a.id.is_empty() && m.id == a.id));
            let author = m.map(|m| m.handle.clone()).or_else(|| by.map(|a| a.name.clone())).unwrap_or_default();
            let author_name = m.map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| author.clone());
            SearchPost {
                id: p.id.clone(),
                thread: p.channel.as_option().map(|c| c.id.clone()).unwrap_or_default(),
                author,
                author_name,
                agent: m.is_some_and(|m| m.kind.to_i32() == 2),
                text: post_text(p),
                at: p.created_at.as_option().map_or(0, |t| t.seconds),
            }
        })
        .collect();
    let threads = got
        .channels
        .iter()
        .map(|c| {
            let post_ids = posts.iter().filter(|p| p.thread == c.id).map(|p| p.id.clone()).collect();
            SearchThread { id: c.id.clone(), title: next_board::title(c), channel: String::new(), post_ids }
        })
        .collect();
    let summaries = linked.map_or(&[][..], |l| l.files.as_slice());
    let files = got
        .files
        .iter()
        .filter_map(|f| summaries.iter().find(|s| s.id == f.id))
        .map(|s| SearchFile { id: s.id.clone(), name: s.name.clone(), kind: s.kind.clone(), thumb_url: s.thumb_url.clone() })
        .collect();
    let tasks_held = linked.map_or(&[][..], |l| l.tasks.as_slice());
    let tasks = got
        .items
        .iter()
        .filter_map(|i| tasks_held.iter().find(|t| (!i.id.is_empty() && t.id == i.id) || (!i.name.is_empty() && t.r#ref == i.name)))
        .map(|t| SearchTask {
            id: t.id.clone(),
            task_ref: t.r#ref.clone(),
            title: t.title.clone(),
            state: t.state.as_option().map(|s| s.name.clone()).unwrap_or_default(),
        })
        .collect();
    SearchResults { posts, threads, files, tasks }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use pointman_client::{Client, Writes};
    use serde_json::{Value, json};

    use super::*;
    use crate::LiveBoard;

    /// Core's answer for "release": two posts in one channel (one by an agent), a post in a DM, a file, a task and an
    /// epic.
    fn release() -> Value {
        json!({
            "posts": [
                {"id": "post_2", "channel": {"id": "ch_1"}, "author": {"id": "mem_2", "name": "airlane"},
                 "createdAt": "2026-11-09T07:00:00Z", "blocks": [{"text": {"markdown": "Release 18 is **out**"}}]},
                {"id": "post_1", "channel": {"id": "ch_1"}, "author": {"id": "mem_1", "name": "james"},
                 "createdAt": "2026-11-08T07:00:00Z", "blocks": [{"text": {"markdown": "Ship the release?"}}]},
                {"id": "post_9", "channel": {"id": "ch_9"}, "author": {"id": "mem_3", "name": "ghost"},
                 "createdAt": "2026-11-07T07:00:00Z", "blocks": [{"text": {"markdown": "release notes"}}]}
            ],
            "channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "Release 18"},
                         {"id": "ch_9", "kind": "KIND_DM", "members": [{"id": "mem_3", "name": "ghost"}, {"id": "mem_1", "name": "james"}]}],
            "files": [{"id": "file_1"}],
            "items": [{"id": "task_7"}, {"id": "epic_2"}],
            "linked": {
                "members": [{"id": "mem_1", "kind": "KIND_PERSON", "handle": "james", "name": "James Briggs"},
                            {"id": "mem_2", "kind": "KIND_AGENT", "handle": "airlane", "name": ""}],
                "files": [{"id": "file_1", "name": "release-notes.pdf", "kind": "document"}],
                "tasks": [{"id": "task_7", "ref": "VEL-18", "title": "Release 18", "state": {"name": "Done"}}],
                "epics": [{"id": "epic_2", "ref": "VEL-2", "title": "Releases"}]
            }
        })
    }

    #[test]
    fn cores_answer_reads_as_swifts_does() {
        let got: pb::SearchPostsResponse = serde_json::from_value(release()).unwrap();
        let r = results_of(&got);
        let posts: Vec<(&str, &str, &str, bool, &str)> =
            r.posts.iter().map(|p| (p.id.as_str(), p.author.as_str(), p.author_name.as_str(), p.agent, p.thread.as_str())).collect();
        assert_eq!(posts, [("post_2", "airlane", "airlane", true, "ch_1"), ("post_1", "james", "James Briggs", false, "ch_1"),
                           ("post_9", "ghost", "ghost", false, "ch_9")], "best first, by their linked members, else the ref's name");
        assert_eq!(r.posts[0].text, "Release 18 is **out**");
        assert!(r.posts[0].at > r.posts[1].at);
        assert_eq!(r.threads, [SearchThread { id: "ch_1".into(), title: "Release 18".into(), channel: String::new(),
                                              post_ids: vec!["post_2".into(), "post_1".into()] },
                               SearchThread { id: "ch_9".into(), title: "ghost, james".into(), channel: String::new(), post_ids: vec!["post_9".into()] }],
                   "each channel with its posts; a DM by its people");
        assert_eq!(r.files, [SearchFile { id: "file_1".into(), name: "release-notes.pdf".into(), kind: "document".into(), thumb_url: None }]);
        assert_eq!(r.tasks, [SearchTask { id: "task_7".into(), task_ref: "VEL-18".into(), title: "Release 18".into(), state: "Done".into() }],
                   "tasks only, as Swift's linked.task");
    }

    #[test]
    fn in_names_one_of_your_channels_and_leaves_the_words() {
        let channels: Vec<Channel> = serde_json::from_value(json!([
            {"id": "ch_7", "kind": "KIND_CHANNEL", "name": "ops"},
            {"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Release 18"},
            {"id": "ch_2", "kind": "KIND_CHANNEL", "name": "ops"}
        ]))
        .unwrap();
        assert_eq!(placed("deploy from:@james", &channels), ("deploy from:@james".into(), In::Everywhere));
        assert_eq!(placed("deploy in:#ops has:file", &channels), ("deploy has:file".into(), In::Channel("ch_7".into())), "the first so named");
        assert_eq!(placed(r#"IN:"release 18" notes"#, &channels), ("notes".into(), In::Channel("ch_3".into())));
        assert_eq!(placed("notes in:ch_2", &channels), ("notes".into(), In::Channel("ch_2".into())), "by its id");
        assert_eq!(placed("in:#a x in:#ops", &channels), ("x".into(), In::Channel("ch_7".into())), "written twice: the last");
        assert_eq!(placed("x in:#nowhere", &channels), ("x".into(), In::Unknown));
        assert_eq!(placed("login: xin:#ops in:", &channels), ("login: xin:#ops in:".into(), In::Everywhere), "not a filter");
    }

    #[test]
    fn the_last_few_searches_are_kept_by_their_words() {
        let mut s = Searches::default();
        s.asked("release");
        assert_eq!((s.load("release"), s.results("release")), (ListLoad::Loading, None));
        s.answered("release", Ok(SearchResults { tasks: vec![SearchTask::default()], ..Default::default() }));
        assert_eq!(s.load("release"), ListLoad::Loaded);
        s.asked("release");
        assert_eq!(s.load("release"), ListLoad::Loading, "asked again");
        assert!(s.results("release").is_some(), "its last answer stays while it's asked again");
        s.answered("release", Err(ListLoad::Failed { why: "down".into(), offline: true }));
        assert!(s.results("release").is_some(), "and when it fails");
        for i in 0..KEPT {
            s.asked(&format!("q{i}"));
        }
        assert_eq!((s.load("release"), s.results("release")), (ListLoad::Loading, None), "the oldest let go past {KEPT}");
        s.answered("release", Ok(SearchResults::default()));
        assert!(s.results("release").is_none(), "an answer for words let go isn't kept");
        assert_eq!(s.load("q0"), ListLoad::Loading);
        assert_eq!(sent("  release  "), Some("release".into()));
        assert_eq!(sent("   "), None);
        assert_eq!(sent(&"x".repeat(600)).map(|q| q.chars().count()), Some(MOST_CHARS));
    }

    fn wait(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A read-only board searches (SearchPosts is in READS): POST …/posts:search with the words and Swift's limit, Loading
    /// until core answers, each search kept under its words, and a refusal Failed in core's words with the last
    /// answer kept.
    #[test]
    fn a_read_only_board_searches_and_keeps_each_answer() {
        let refuse = Arc::new(AtomicBool::new(false));
        let r2 = refuse.clone();
        let (url, seen) = next_device::stand_in::core(move |method, path, body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("POST", "/v1/workspaces/ws_1/posts:search") if r2.load(Ordering::SeqCst) => {
                    (503, json!({"error": {"code": "unavailable", "message": "Search is being rebuilt"}}))
                }
                ("POST", "/v1/workspaces/ws_1/posts:search") if body["query"] == "release" => (200, release()),
                ("POST", "/v1/workspaces/ws_1/posts:search") => (200, json!({})),
                _ => (200, json!({})),
            }
        });
        let mut b = LiveBoard::with_client(Client::new(&url, "tok").with_writes(Writes::None));
        assert_eq!(b.search_load("release"), ListLoad::Loading, "not asked yet");
        b.search("release");
        assert_eq!(b.search_load("release"), ListLoad::Loading);
        wait("release never came", || b.search_load("release") == ListLoad::Loaded);
        let r = b.search_results("release").unwrap();
        assert_eq!((r.posts.len(), r.threads.len(), r.files.len(), r.tasks.len()), (3, 2, 1, 1));
        b.search("deploy");
        wait("deploy never came", || b.search_load("deploy") == ListLoad::Loaded);
        assert_eq!(b.search_results("deploy"), Some(SearchResults::default()));
        assert_eq!(b.search_results("release"), Some(r.clone()), "kept under its words");
        let asked: Vec<(String, String, Value)> = seen.lock().unwrap().clone();
        let sent: Vec<&Value> = asked.iter().filter(|(m, p, _)| m == "POST" && p.ends_with("/posts:search")).map(|(_, _, b)| b).collect();
        assert_eq!(sent.len(), 2, "{asked:?}");
        assert_eq!((&sent[0]["query"], &sent[0]["limit"]), (&json!("release"), &json!(SEARCH_LIMIT)));
        assert!(asked.iter().all(|(m, p, _)| m == "GET" || p.ends_with("/posts:search")), "reads only: {asked:?}");
        refuse.store(true, Ordering::SeqCst);
        b.search("release");
        wait("never failed", || matches!(b.search_load("release"), ListLoad::Failed { .. }));
        assert_eq!(b.search_load("release"), ListLoad::Failed { why: "Search is being rebuilt".into(), offline: false });
        assert_eq!(b.search_results("release"), Some(r), "its last answer stays");
        assert_eq!(b.error(), None, "a failed search isn't the board's failing");
    }
}
