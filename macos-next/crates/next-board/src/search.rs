//! Searching the board (VEL-67): core's SearchPosts as the Swift Mac app asks it (BoardV1+Board.swift:431) and reads
//! its answer (V1Models.swift's `search`): the posts that match, best first; the threads they're in, each with its
//! matching posts; files by name; and tasks by their words. The screen waits for typing to pause before it asks
//! ([`crate::Board::search`]), then reads the answer for those words ([`crate::Board::search_results`]) and how far it
//! got ([`crate::Board::search_load`]).

use crate::{Board, Post, post_text};

/// How many posts a search asks for (SearchResultsView's `api.search(q, limit: 60)`).
pub const SEARCH_LIMIT: i32 = 60;

/// The most tasks an answer has (core's SearchPostsResponse.items: "at most 5").
pub const SEARCH_TASKS: usize = 5;

/// What the board found for some words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// the posts that match, best first
    pub posts: Vec<SearchPost>,
    /// the threads they're in, once each, in the posts' order
    pub threads: Vec<SearchThread>,
    /// files whose name has the words
    pub files: Vec<SearchFile>,
    /// tasks that match by their words, a ref typed whole first; at most [`SEARCH_TASKS`]
    pub tasks: Vec<SearchTask>,
}

/// A post that matched, as its row needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchPost {
    pub id: String,
    /// the thread it's in
    pub thread: String,
    /// who wrote it, by handle
    pub author: String,
    /// their name, else their handle
    pub author_name: String,
    /// whether they're an agent (the row's face)
    pub agent: bool,
    /// all its words (`post_text`), for the row to cut a snippet around the first match
    pub text: String,
    /// when it was posted, in seconds
    pub at: i64,
}

/// A thread with matches: its title, its channel (by id), and its posts that matched, best first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchThread {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub post_ids: Vec<String>,
}

/// A file whose name has the words, as core's `linked.files` summarises it (no path: core's summary has none).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchFile {
    pub id: String,
    pub name: String,
    /// its kind, by name ("image", "video", …)
    pub kind: String,
    /// a screen-sized picture of it, when it has one
    pub thumb_url: Option<String>,
}

/// A task that matched, as its row needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchTask {
    pub id: String,
    /// its ref (VEL-67)
    pub task_ref: String,
    pub title: String,
    /// its state's name ("In progress")
    pub state: String,
}

/// The words a search looks for: lowercased, without filters (`from:@james`, `in:#ops`, `has:file`).
pub fn search_words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .filter(|w| !w.contains(':'))
        .flat_map(|w| w.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `text` has every word, each as the start of one of its words (the fixture's matching; core's is its own).
pub fn has_words(text: &str, words: &[String]) -> bool {
    let theirs: Vec<String> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    !words.is_empty() && words.iter().all(|w| theirs.iter().any(|t| t.starts_with(w.as_str())))
}

/// What a board found for `query` from what it holds: the fixture's search. Posts whose words have every word (the
/// newest first, at most [`SEARCH_LIMIT`]), their threads, files whose name has them, and tasks by their title or a
/// ref typed whole.
pub fn search_held(b: &dyn Board, query: &str) -> SearchResults {
    let words = search_words(query);
    let members = b.members();
    let whole = query.trim().to_uppercase();
    let mut found: Vec<(Post, String)> = vec![];
    let mut threads: Vec<(crate::Thread, String)> = vec![];
    let mut files: Vec<SearchFile> = vec![];
    for c in b.channels() {
        for t in b.threads(&c.id) {
            for p in b.posts_shared(&t.id).iter() {
                if has_words(&post_text(p), &words) {
                    found.push((p.clone(), t.id.clone()));
                }
            }
            threads.push((t.clone(), c.id.clone()));
            let held = b.thread_files(&t.id);
            for f in &held.linked.files {
                if has_words(&f.name, &words) && !files.iter().any(|x| x.id == f.id) {
                    files.push(SearchFile { id: f.id.clone(), name: f.name.clone(), kind: f.kind.clone(), thumb_url: f.thumb_url.clone() });
                }
            }
        }
    }
    found.sort_by_key(|(p, _)| std::cmp::Reverse(p.created_at.as_option().map(|t| (t.seconds, t.nanos)).unwrap_or_default()));
    found.truncate(SEARCH_LIMIT as usize);
    let posts: Vec<SearchPost> = found
        .iter()
        .map(|(p, thread)| {
            let by = p.author.as_option();
            let m = by.and_then(|a| members.iter().find(|m| m.id == a.id || (!a.name.is_empty() && m.handle == a.name)));
            let author = m.map(|m| m.handle.clone()).or_else(|| by.map(|a| a.name.clone())).unwrap_or_default();
            let author_name = m.map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| author.clone());
            SearchPost {
                id: p.id.clone(),
                thread: thread.clone(),
                author,
                author_name,
                agent: m.is_some_and(|m| m.kind.to_i32() == 2),
                text: post_text(p),
                at: p.created_at.as_option().map_or(0, |t| t.seconds),
            }
        })
        .collect();
    let mut hit_threads: Vec<SearchThread> = vec![];
    for p in &posts {
        if hit_threads.iter().any(|t| t.id == p.thread) {
            continue;
        }
        let Some((t, channel)) = threads.iter().find(|(t, _)| t.id == p.thread) else { continue };
        let post_ids = posts.iter().filter(|q| q.thread == t.id).map(|q| q.id.clone()).collect();
        hit_threads.push(SearchThread { id: t.id.clone(), title: t.title.clone(), channel: channel.clone(), post_ids });
    }
    let mut tasks: Vec<SearchTask> = vec![];
    for project in b.projects() {
        for t in b.tasks(&project.id) {
            let work = t.work.as_option();
            let title = work.map(|w| w.title.clone()).unwrap_or_default();
            let state = work.and_then(|w| w.state.as_option()).map(|s| s.name.clone()).unwrap_or_default();
            let row = SearchTask { id: t.id.clone(), task_ref: t.r#ref.clone(), title: title.clone(), state };
            if !t.r#ref.is_empty() && t.r#ref == whole {
                tasks.insert(0, row);
            } else if has_words(&title, &words) {
                tasks.push(row);
            }
        }
    }
    tasks.truncate(SEARCH_TASKS);
    SearchResults { posts, threads: hit_threads, files, tasks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FixtureBoard, ListLoad};

    #[test]
    fn the_words_are_the_querys_without_its_filters() {
        assert_eq!(search_words("from:@james Release-18 in:#ops  notes"), ["release", "18", "notes"]);
        assert!(search_words("has:file").is_empty());
        assert!(has_words("Release 18 is out", &search_words("rel 18")), "a word's start");
        assert!(!has_words("Release 18 is out", &search_words("release 19")), "every word");
        assert!(!has_words("anything", &[]), "no words: nothing matches");
    }

    /// The fixture answers once it's asked: Loading before, then the posts with every word (newest first), their
    /// threads with their matching posts, files by name and tasks by title; a ref typed whole is that task, first.
    #[test]
    fn the_fixture_answers_the_words_once_asked() {
        let mut b = FixtureBoard::new();
        assert_eq!(b.search_load("release"), ListLoad::Loading, "not asked yet");
        assert!(b.search_results("release").is_none());
        b.search("release");
        assert_eq!(b.search_load("release"), ListLoad::Loaded);
        let r = b.search_results("release").expect("answered");
        assert!(!r.posts.is_empty() && !r.threads.is_empty(), "the fixture has posts about releases");
        for p in &r.posts {
            assert!(has_words(&p.text, &search_words("release")), "{p:?}");
            assert!(!p.author.is_empty() && !p.author_name.is_empty() && p.at > 0, "{p:?}");
        }
        let at: Vec<i64> = r.posts.iter().map(|p| p.at).collect();
        assert!(at.windows(2).all(|w| w[0] >= w[1]), "newest first: {at:?}");
        for t in &r.threads {
            assert!(!t.post_ids.is_empty() && !t.channel.is_empty() && !t.title.is_empty(), "{t:?}");
            assert!(t.post_ids.iter().all(|id| r.posts.iter().any(|p| p.id == *id && p.thread == t.id)));
        }
        assert_eq!(r.threads.len(), {
            let mut ts: Vec<&str> = r.posts.iter().map(|p| p.thread.as_str()).collect();
            ts.dedup();
            ts.sort();
            ts.dedup();
            ts.len()
        }, "each thread once");
        assert!(b.search_results("nothing-matches-this").is_none(), "other words aren't asked");
        b.search("zzqx nothing matches");
        assert_eq!(b.search_results("zzqx nothing matches"), Some(SearchResults::default()), "asked, and none");
    }

    #[test]
    fn files_match_by_their_name() {
        let mut b = FixtureBoard::new();
        let file = b.channels().iter().flat_map(|c| b.threads(&c.id)).flat_map(|t| b.thread_files(&t.id).linked.files.clone())
            .find(|f| f.name.chars().any(char::is_alphabetic)).expect("the fixture has files");
        let word: String = file.name.split(|c: char| !c.is_alphanumeric()).find(|w| w.len() > 2).unwrap().to_string();
        b.search(&word);
        let r = b.search_results(&word).unwrap();
        assert!(r.files.iter().any(|f| f.id == file.id && f.name == file.name && f.kind == file.kind), "{word}: {:?}", r.files);
        assert!(r.files.iter().all(|f| has_words(&f.name, &search_words(&word))));
    }

    #[test]
    fn a_ref_typed_whole_is_that_task_first() {
        let mut b = FixtureBoard::new();
        let projects = b.projects();
        let task = projects.iter().flat_map(|p| b.tasks(&p.id)).find(|t| !t.r#ref.is_empty()).expect("the fixture has tasks");
        let r#ref = task.r#ref.clone();
        b.search(&r#ref.to_lowercase());
        let r = b.search_results(&r#ref.to_lowercase()).unwrap();
        assert_eq!(r.tasks.first().map(|t| t.task_ref.as_str()), Some(r#ref.as_str()));
        assert!(r.tasks.len() <= SEARCH_TASKS);
    }

    #[test]
    fn a_failed_search_says_why_and_has_no_results() {
        let mut b = FixtureBoard::new();
        b.loads.insert("search".into(), ListLoad::Failed { why: "search is down".into(), offline: true });
        b.search("release");
        assert_eq!(b.search_load("release"), ListLoad::Failed { why: "search is down".into(), offline: true });
        assert!(b.search_results("release").is_none());
    }

    /// A board that can't search says so, rather than looking as if it's still loading.
    #[test]
    fn a_board_without_search_says_it_cant() {
        use crate::*;
        struct Bare;
        impl Board for Bare {
            fn me(&self) -> String { String::new() }
            fn counts(&self) -> Counts { Counts::default() }
            fn projects(&self) -> Vec<Project> { vec![] }
            fn channels(&self) -> Vec<Channel> { vec![] }
            fn groups(&self) -> Vec<Group> { vec![] }
            fn threads(&self, _: &str) -> Vec<Thread> { vec![] }
            fn inbox(&self) -> Vec<Thread> { vec![] }
            fn needs_you(&self) -> Vec<Thread> { vec![] }
            fn tasks(&self, _: &str) -> Vec<Task> { vec![] }
            fn panes(&self) -> Vec<Pane> { vec![] }
            fn posts(&self, _: &str) -> Vec<Post> { vec![] }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> { None }
            fn read(&mut self, _: &str) {}
        }
        let mut b = Bare;
        b.search("release");
        assert!(b.search_results("release").is_none());
        assert!(matches!(b.search_load("release"), ListLoad::Failed { offline: false, .. }));
    }
}
