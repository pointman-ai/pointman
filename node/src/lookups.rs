//! Which session made a board call (MB-350), as the Python node's `lookups_loop` and agent/sessions.py's
//! `Finder` did: on with `run --reports`.
//!
//! Core asks (a long poll on `/v1/node/agent/lookups`) for the calls whose session it doesn't know yet, by
//! tool-use id. Claude Code writes a tool call's id to the session's transcript within ~150 ms of the call,
//! so the call is in exactly one session's transcript here, or none: the node looks in the open sessions'
//! (Claude Code's registry) and anything else written in the last couple of minutes, a few times over.
//!
//! Core waits 3.5 s for an answer. A look that takes longer than [`LOOKUP_BUDGET`] (a read that stalls:
//! macOS's sandboxd, 8 Oct) is answered "not found yet" and carries on, answering late if it finds them;
//! one that finished without finding a call looks again for longer ([`LATE_WAITS`]), as the line can land
//! after the call returns. Core uses a late answer from the session's next call.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use regex::bytes::RegexSet;
use serde_json::{json, Map, Value};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::stream::Stream;

/// Core waits 3.5 s for an answer: past this, answer "not found yet" and keep looking.
pub const LOOKUP_BUDGET: Duration = Duration::from_secs(3);
/// When to look (seconds after the question): the transcript line can land just after the call.
pub const QUICK_WAITS: [f64; 6] = [0.0, 0.15, 0.4, 0.8, 1.4, 2.2];
/// After the quick look: when to look again for a call it missed.
pub const LATE_WAITS: [f64; 6] = [0.5, 1.5, 3.0, 5.0, 8.0, 12.0];
/// A tool call is near the end of its transcript.
const TAIL: u64 = 4 * 1024 * 1024;
/// A transcript the registry doesn't list is looked in if it was written this recently.
const RECENT: f64 = 120.0;
/// Core holds the poll this long when there's nothing new...
const POLL_WAIT: u64 = 25;
/// ...so a poll stuck on a stalled connection gives up soon after (a session's call waits on the answer).
const POLL_TIMEOUT: Duration = Duration::from_secs(33);
/// Reads at once, each on the blocking pool: one that stalls holds one of these, never the loop.
const LOOKS: usize = 4;
/// Calls already answered, kept so a poll that lists them again doesn't look again.
const ANSWERED: usize = 500;
const PATH: &str = "/v1/node/agent/lookups";

/// The end of a file, or None when it can't be read.
fn tail(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.seek(SeekFrom::End(0)).ok()?;
    f.seek(SeekFrom::Start(size.saturating_sub(TAIL))).ok()?;
    let mut out = Vec::with_capacity(size.min(TAIL) as usize);
    f.take(TAIL).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Which session's transcript holds a tool call.
pub struct Finder {
    pub projects: PathBuf,
    pub registry: PathBuf,
    pub claude_json: PathBuf,
    /// session id -> its transcript
    paths: Mutex<HashMap<String, PathBuf>>,
}

impl Finder {
    pub fn new(projects: PathBuf, registry: PathBuf, claude_json: PathBuf) -> Self {
        Finder { projects, registry, claude_json, paths: Mutex::default() }
    }

    fn transcript(&self, session_id: &str) -> Option<PathBuf> {
        if session_id.is_empty() || session_id.contains('/') || session_id.starts_with('.') {
            return None;
        }
        let known = self.paths.lock().unwrap().get(session_id).cloned();
        if let Some(p) = known.filter(|p| p.exists()) {
            return Some(p);
        }
        let name = format!("{session_id}.jsonl");
        let p = std::fs::read_dir(&self.projects)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join(&name))
            .find(|p| p.exists())?;
        self.paths.lock().unwrap().insert(session_id.to_string(), p.clone());
        Some(p)
    }

    /// One look for each call: the session whose transcript's tail holds its id, or None. The open
    /// sessions' transcripts first, then anything written in the last couple of minutes (a session the
    /// registry doesn't list). `reading` says which transcript it's in, for a look that stalls.
    pub fn find(&self, tool_use_ids: &[String], reading: &Mutex<Option<PathBuf>>) -> Vec<Option<String>> {
        let mut out = vec![None; tool_use_ids.len()];
        let Ok(set) = RegexSet::new(tool_use_ids.iter().map(|t| regex::escape(t))) else { return out };
        let mut left = tool_use_ids.len();
        // how many more it found in this transcript
        let look = |session: &str, p: &Path, out: &mut Vec<Option<String>>| -> usize {
            *reading.lock().unwrap() = Some(p.to_path_buf());
            let Some(text) = tail(p) else { return 0 };
            let mut n = 0;
            for i in set.matches(&text).iter() {
                if out[i].is_none() {
                    out[i] = Some(session.to_string());
                    n += 1;
                }
            }
            n
        };
        let mut seen = HashSet::new();
        for s in crate::reports::live_sessions(&self.registry, &self.claude_json, &[]) {
            let Some(sid) = s["session_id"].as_str() else { continue };
            let Some(p) = self.transcript(sid) else { continue };
            left -= look(sid, &p, &mut out);
            seen.insert(p);
            if left == 0 {
                return out;
            }
        }
        let now = SystemTime::now();
        for folder in std::fs::read_dir(&self.projects).into_iter().flatten().flatten() {
            for entry in std::fs::read_dir(folder.path()).into_iter().flatten().flatten() {
                let p = entry.path();
                if p.extension().is_none_or(|e| e != "jsonl") || seen.contains(&p) {
                    continue;
                }
                let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok());
                if age.is_none_or(|a| a.as_secs_f64() > RECENT) {
                    continue;
                }
                let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
                left -= look(&stem, &p, &mut out);
                if left == 0 {
                    return out;
                }
            }
        }
        out
    }
}

/// Looks on the blocking pool, at most [`LOOKS`] reading at once.
#[derive(Clone)]
struct Looker {
    finder: Arc<Finder>,
    looks: Arc<Semaphore>,
}

type Found = Vec<(String, Option<String>)>;

impl Looker {
    /// Each call's session, looking at each of `waits` (seconds from now) while some aren't found. The
    /// waits are the runtime's; only the reads take a thread, and a read that stalls keeps its permit, so
    /// stalled reads never pile up past [`LOOKS`].
    async fn resolve(&self, ids: Vec<String>, waits: &[f64], reading: Arc<Mutex<Option<PathBuf>>>) -> Found {
        let mut out: Found = ids.into_iter().map(|t| (t, None)).collect();
        let start = tokio::time::Instant::now();
        for w in waits {
            tokio::time::sleep_until(start + Duration::from_secs_f64(*w)).await;
            let left: Vec<String> = out.iter().filter(|(_, s)| s.is_none()).map(|(t, _)| t.clone()).collect();
            let Ok(permit) = self.looks.clone().acquire_owned().await else { break };
            let (finder, r) = (self.finder.clone(), reading.clone());
            let look = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let found = finder.find(&left, &r);
                left.into_iter().zip(found).collect::<HashMap<_, _>>()
            });
            match look.await {
                Ok(found) => {
                    for (t, s) in out.iter_mut().filter(|(_, s)| s.is_none()) {
                        *s = found.get(t.as_str()).cloned().flatten();
                    }
                }
                Err(e) => warn!("lookups: a look failed: {e}"),
            }
            if out.iter().all(|(_, s)| s.is_some()) {
                break;
            }
        }
        out
    }
}

/// The last 8 characters of a tool-use id, for the log.
fn short(t: &str) -> &str {
    t.char_indices().rev().nth(7).map_or(t, |(i, _)| &t[i..])
}

pub struct Lookups {
    pub stream: Arc<Stream>,
    pub machine: String,
    /// ~/.claude/projects
    pub projects: PathBuf,
    /// ~/.claude/sessions
    pub registry: PathBuf,
    /// ~/.claude.json
    pub claude_json: PathBuf,
}

struct Answers {
    stream: Arc<Stream>,
    machine: String,
    looker: Looker,
}

impl Answers {
    async fn post(&self, found: &[(String, Option<String>)]) -> Result<(), String> {
        let results: Vec<Value> = found.iter().map(|(t, s)| json!({"tool_use_id": t, "session_id": s})).collect();
        let body = json!({"machine": self.machine, "results": results});
        let raw = serde_json::value::to_raw_value(&body).map_err(|e| e.to_string())?;
        match self.stream.call("POST", PATH, &Map::new(), &BTreeMap::new(), Some(&raw)).await {
            Ok(r) if r.status < 300 => Ok(()),
            Ok(r) => Err(format!("core answered {}", r.status)),
            Err(e) => Err(e.to_string()),
        }
    }

    /// A stalled look that finished after all: tell core what it found.
    async fn post_late(self: Arc<Self>, job: JoinHandle<Found>, started: Instant) {
        let hits: Found = match job.await {
            Ok(found) => found.into_iter().filter(|(_, s)| s.is_some()).collect(),
            Err(e) => return warn!("lookups: a stalled look failed: {e}"),
        };
        if hits.is_empty() {
            return;
        }
        match self.post(&hits).await {
            Ok(()) => {
                for (t, s) in &hits {
                    let s = s.as_deref().unwrap_or_default();
                    info!(
                        "sessions: call {} came from {s} (found late, {:.1}s)",
                        short(t),
                        started.elapsed().as_secs_f64()
                    );
                }
            }
            Err(e) => warn!("lookups: {e}"),
        }
    }

    /// Keeps looking for a call the quick look missed: its transcript line can land after that (even
    /// after the call returns).
    async fn late_lookup(self: Arc<Self>, tool_use_id: String, started: Instant) {
        let found = self.looker.resolve(vec![tool_use_id], &LATE_WAITS, Arc::default()).await;
        let hits: Found = found.into_iter().filter(|(_, s)| s.is_some()).collect();
        let Some((t, Some(s))) = hits.first() else { return };
        match self.post(&hits).await {
            Ok(()) => {
                info!("sessions: call {} came from {s} (found late, {:.1}s)", short(t), started.elapsed().as_secs_f64())
            }
            Err(e) => warn!("lookups: {e}"),
        }
    }
}

impl Lookups {
    pub fn start(self) {
        tokio::spawn(self.run());
    }

    /// Answers core's "which session made this call?" until core says it doesn't ask (a 404).
    async fn run(self) {
        let finder = Finder::new(self.projects, self.registry, self.claude_json);
        let looker = Looker { finder: Arc::new(finder), looks: Arc::new(Semaphore::new(LOOKS)) };
        let me = Arc::new(Answers { stream: self.stream, machine: self.machine, looker });
        let (mut etag, mut answered) = (None::<String>, VecDeque::<String>::new());
        let no_headers = BTreeMap::new();
        loop {
            let mut query = Map::new();
            query.insert("wait".into(), json!(POLL_WAIT));
            if let Some(e) = &etag {
                query.insert("after".into(), json!(e));
            }
            let asked = me.stream.call("GET", PATH, &query, &no_headers, None);
            let problem = match tokio::time::timeout(POLL_TIMEOUT, asked).await {
                Ok(Ok(r)) if r.status == 404 => return info!("lookups: core doesn't ask for them (404); stopping"),
                Ok(Ok(r)) if r.status < 300 => {
                    let body: Value =
                        r.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
                    match (body["etag"].as_str(), body["lookups"].as_array()) {
                        (Some(e), Some(l)) => {
                            etag = Some(e.to_string());
                            let todo: Vec<String> = l
                                .iter()
                                .filter_map(Value::as_str)
                                .filter(|t| !answered.iter().any(|a| a == t))
                                .map(String::from)
                                .collect();
                            if !todo.is_empty() {
                                me.answer(todo, &mut answered).await;
                            }
                            continue;
                        }
                        _ => "an answer without an etag or lookups".to_string(),
                    }
                }
                Ok(Ok(r)) => format!("core answered {}", r.status),
                Ok(Err(e)) => e.to_string(),
                Err(_) => format!("no answer in {POLL_TIMEOUT:?}"),
            };
            warn!("lookups: couldn't ask core ({problem}); trying again");
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }
}

impl Answers {
    /// One poll's calls: a quick look within the budget, the answers, then late looks for what it missed.
    async fn answer(self: &Arc<Self>, todo: Vec<String>, answered: &mut VecDeque<String>) {
        let started = Instant::now();
        let reading: Arc<Mutex<Option<PathBuf>>> = Arc::default();
        let mut job = tokio::spawn({
            let (looker, ids, reading) = (self.looker.clone(), todo.clone(), reading.clone());
            async move { looker.resolve(ids, &QUICK_WAITS, reading).await }
        });
        let none = || todo.iter().map(|t| (t.clone(), None)).collect::<Found>();
        let (found, done) = match tokio::time::timeout(LOOKUP_BUDGET, &mut job).await {
            Ok(Ok(found)) => (found, true),
            Ok(Err(e)) => {
                warn!("lookups: a look failed ({e}); answering not found");
                (none(), true)
            }
            Err(_) => {
                let at = reading.lock().unwrap().clone();
                warn!(
                    "lookups: still looking for {} call(s) after {LOOKUP_BUDGET:?} (reading {at:?}): answering not \
                     found for now",
                    todo.len()
                );
                tokio::spawn(self.clone().post_late(job, started));
                (none(), false)
            }
        };
        match self.post(&found).await {
            Ok(()) => {
                answered.extend(todo.iter().cloned());
                while answered.len() > ANSWERED {
                    answered.pop_front();
                }
                for (t, s) in &found {
                    let s = s.as_deref().unwrap_or("no session here yet");
                    info!("sessions: call {} came from {s} ({:.1}s)", short(t), started.elapsed().as_secs_f64());
                }
            }
            Err(e) => warn!("lookups: {e}"),
        }
        if done {
            for (t, _) in found.into_iter().filter(|(_, s)| s.is_none()) {
                tokio::spawn(self.clone().late_lookup(t, started));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    use crate::proto::Offer;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-lookups-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A made-up ~/.claude: `projects`, `sessions` (the registry) and `.claude.json`.
    struct Claude {
        root: PathBuf,
    }

    impl Claude {
        fn new(tag: &str) -> Self {
            let root = scratch(tag);
            std::fs::create_dir_all(root.join("projects")).unwrap();
            std::fs::create_dir_all(root.join("sessions")).unwrap();
            std::fs::write(root.join("claude.json"), "{}").unwrap();
            Claude { root }
        }

        fn finder(&self) -> Finder {
            Finder::new(self.root.join("projects"), self.root.join("sessions"), self.root.join("claude.json"))
        }

        /// An open session (this test's own pid, so it's alive) with its transcript.
        fn open(&self, n: u32, sid: &str, folder: &str) -> PathBuf {
            let entry = json!({"pid": std::process::id(), "sessionId": sid, "cwd": format!("/Users/x/{folder}")});
            std::fs::write(self.root.join(format!("sessions/{n}.json")), entry.to_string()).unwrap();
            self.transcript(sid, folder)
        }

        fn transcript(&self, sid: &str, folder: &str) -> PathBuf {
            let p = self.root.join(format!("projects/-Users-x-{folder}/{sid}.jsonl"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::OpenOptions::new().create(true).append(true).open(&p).unwrap();
            p
        }
    }

    fn call(p: &Path, id: &str) {
        let line = json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id}]}});
        let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
        writeln!(f, "{line}").unwrap();
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_call_is_found_in_its_sessions_transcript() {
        let c = Claude::new("find");
        let a = c.open(1, "sess-a", "scene");
        let b = c.open(2, "sess-b", "board");
        call(&a, "toolu_A1");
        call(&b, "toolu_B1");
        call(&b, "toolu_B2");
        // a session the registry doesn't list, written just now
        let loose = c.transcript("sess-loose", "other");
        call(&loose, "toolu_L1");
        // and one written long ago
        let old = c.transcript("sess-old", "other");
        call(&old, "toolu_O1");
        let long_ago = SystemTime::now() - Duration::from_secs(600);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();

        let f = c.finder();
        let reading = Mutex::default();
        let got = f.find(&ids(&["toolu_B2", "toolu_A1", "toolu_L1", "toolu_O1", "toolu_none"]), &reading);
        let want: Vec<Option<String>> =
            vec![Some("sess-b".into()), Some("sess-a".into()), Some("sess-loose".into()), None, None];
        assert_eq!(got, want);
        assert!(reading.lock().unwrap().is_some());
        // regex characters in an id are only characters
        assert_eq!(f.find(&ids(&["toolu_.*"]), &reading), vec![None]);
    }

    #[test]
    fn only_a_transcripts_tail_is_read() {
        let c = Claude::new("tail");
        let a = c.open(1, "sess-a", "scene");
        call(&a, "toolu_EARLY");
        let mut f = std::fs::OpenOptions::new().append(true).open(&a).unwrap();
        f.write_all(&vec![b'x'; TAIL as usize]).unwrap();
        drop(f);
        call(&a, "toolu_LATE");
        let got = c.finder().find(&ids(&["toolu_EARLY", "toolu_LATE"]), &Mutex::default());
        assert_eq!(got, vec![None, Some("sess-a".to_string())]);
    }

    #[tokio::test]
    async fn a_call_written_just_after_the_question_is_found_on_a_second_look() {
        let c = Claude::new("again");
        let a = c.open(1, "sess-a", "scene");
        let looker = Looker { finder: Arc::new(c.finder()), looks: Arc::new(Semaphore::new(LOOKS)) };
        let writer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            call(&a, "toolu_SOON");
        });
        let started = Instant::now();
        let got = looker.resolve(ids(&["toolu_SOON"]), &QUICK_WAITS, Arc::default()).await;
        writer.await.unwrap();
        assert_eq!(got, vec![("toolu_SOON".to_string(), Some("sess-a".to_string()))]);
        assert!(started.elapsed() < Duration::from_secs(2), "it stops looking once found");
    }

    #[test]
    fn a_short_id_for_the_log() {
        assert_eq!(short("toolu_0123456789"), "23456789");
        assert_eq!(short("abc"), "abc");
    }

    /// Core over the stream: lookups polls answered from `polls` in turn (then held, as core does), and
    /// every POST's results.
    fn fake_core(stream: &Arc<Stream>, polls: Vec<Value>) -> Arc<Mutex<Vec<Value>>> {
        let mut frames = stream.connect_for_test();
        let posted: Arc<Mutex<Vec<Value>>> = Arc::default();
        let (s, seen) = (stream.clone(), posted.clone());
        tokio::spawn(async move {
            let mut polls = polls.into_iter();
            while let Some(frame) = frames.recv().await {
                let f: Value = crate::stream::Stream::today_for_test(&frame);
                if f["t"] != "call" {
                    continue;
                }
                let id = f["id"].as_u64().unwrap();
                assert_eq!(f["path"], PATH);
                if f["method"] == "POST" {
                    assert_eq!(f["body"]["machine"], "mac-test");
                    seen.lock().unwrap().extend(f["body"]["results"].as_array().unwrap().iter().cloned());
                    s.answer_for_test(id, 200, &json!({"ok": true}));
                } else if let Some(p) = polls.next() {
                    assert_eq!(f["query"]["wait"], 25);
                    s.answer_for_test(id, p["status"].as_u64().unwrap_or(200) as u16, &p);
                }
            }
        });
        posted
    }

    #[tokio::test]
    async fn the_loop_answers_each_call_once_and_late_for_one_written_after() {
        let c = Claude::new("loop");
        let a = c.open(1, "sess-a", "scene");
        call(&a, "toolu_NOW");
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let polls = vec![
            json!({"etag": "e1", "lookups": ["toolu_NOW", "toolu_LATER"]}),
            // the same calls again (core's not caught up): not looked for twice
            json!({"etag": "e2", "lookups": ["toolu_NOW", "toolu_LATER"]}),
        ];
        let posted = fake_core(&stream, polls);
        let lookups = Lookups {
            stream: stream.clone(),
            machine: "mac-test".into(),
            projects: c.root.join("projects"),
            registry: c.root.join("sessions"),
            claude_json: c.root.join("claude.json"),
        };
        let run = tokio::spawn(lookups.run());
        // past the quick look (2.2 s), inside the late one's
        tokio::time::sleep(Duration::from_millis(3500)).await;
        call(&a, "toolu_LATER");
        tokio::time::sleep(Duration::from_millis(3000)).await;
        run.abort();
        let posted = posted.lock().unwrap().clone();
        assert_eq!(
            posted,
            vec![
                json!({"tool_use_id": "toolu_NOW", "session_id": "sess-a"}),
                json!({"tool_use_id": "toolu_LATER", "session_id": null}),
                json!({"tool_use_id": "toolu_LATER", "session_id": "sess-a"}),
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_look_that_stalls_is_answered_not_found_then_late() {
        let c = Claude::new("stall");
        // a transcript that's a FIFO: opening it waits for a writer, as a read stuck in sandboxd did
        let stuck = c.open(1, "sess-0", "stuck");
        std::fs::remove_file(&stuck).unwrap();
        let path = std::ffi::CString::new(stuck.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let a = c.open(2, "sess-a", "scene");
        call(&a, "toolu_X");
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let posted = fake_core(&stream, vec![json!({"etag": "e1", "lookups": ["toolu_X"]})]);
        let lookups = Lookups {
            stream: stream.clone(),
            machine: "mac-test".into(),
            projects: c.root.join("projects"),
            registry: c.root.join("sessions"),
            claude_json: c.root.join("claude.json"),
        };
        let run = tokio::spawn(lookups.run());
        tokio::time::sleep(LOOKUP_BUDGET + Duration::from_millis(500)).await;
        assert_eq!(*posted.lock().unwrap(), vec![json!({"tool_use_id": "toolu_X", "session_id": null})]);
        // the read comes unstuck: the look goes on and answers late
        tokio::task::spawn_blocking(move || drop(std::fs::OpenOptions::new().write(true).open(&stuck).unwrap()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        run.abort();
        assert_eq!(posted.lock().unwrap()[1..], [json!({"tool_use_id": "toolu_X", "session_id": "sess-a"})]);
    }

    #[tokio::test]
    async fn a_core_without_lookups_stops_the_loop() {
        let c = Claude::new("404");
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        fake_core(&stream, vec![json!({"status": 404, "detail": "Not Found"})]);
        let lookups = Lookups {
            stream: stream.clone(),
            machine: "mac-test".into(),
            projects: c.root.join("projects"),
            registry: c.root.join("sessions"),
            claude_json: c.root.join("claude.json"),
        };
        tokio::time::timeout(Duration::from_secs(5), lookups.run()).await.expect("stops on a 404");
    }
}
