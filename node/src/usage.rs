//! This machine's usage, for the board's telemetry (server/usage.py), as the Python node's `usage_loop`
//! and agent/usage.py's `Scanner` did (MB-350): on with `run --reports`.
//!
//! Claude Code writes each model call to the session's transcript (~/.claude/projects/<folder>/
//! <session>.jsonl, and a subagent's under <session>/subagents/) with the tokens it used. The node reads
//! them all when it starts (the last 35 days) and then only what's new, and reports per session, quarter
//! hour and model: tokens, model calls, and time spent working (the gaps between a session's entries, up
//! to 5 minutes each), every minute, to `/v1/node/agent/usage`.
//!
//! Nothing counts twice: a message is written once per content block with the same usage, so it counts
//! once; a forked session's transcript starts with a copy of its parent's history, so entries older than
//! the file itself are skipped; and a report holds totals, which core puts in place of what it had, so one
//! that's sent twice counts once.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{File, Metadata};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::bytes::Regex;
use serde_json::{json, Map, Value};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use crate::stream::{CallError, Reply, Stream};

pub const DAYS: u64 = 35;
/// A longer gap between a session's entries isn't working time.
pub const IDLE: f64 = 300.0;
/// The board draws today in quarter hours (it replaces a bucket it's sent again).
pub const QUARTER: f64 = 900.0;
/// Rows per report.
const BATCH: usize = 2000;
const EVERY: Duration = Duration::from_secs(60);
/// The loop waits this long for a scan, then sends what's waiting and looks again next time round, so a
/// transcript read that stalls (macOS's sandboxd, 8 Oct) holds up neither the runtime nor the reports.
const SCAN_WAIT: Duration = Duration::from_secs(50);

static TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""timestamp":\s*"([^"]+)""#).unwrap());
static CWD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""cwd":\s*"([^"]*)""#).unwrap());
static USAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""usage""#).unwrap());
static ASSISTANT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""assistant""#).unwrap());
const FIELDS: [(&str, &str); 4] = [
    ("input", "input_tokens"),
    ("output", "output_tokens"),
    ("cache_read", "cache_read_input_tokens"),
    ("cache_write", "cache_creation_input_tokens"),
];

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn secs(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// An ISO 8601 time as Unix seconds (Claude Code writes `2026-10-09T12:34:56.789Z`); None when it isn't
/// one. One without a zone is taken as UTC (Python's fromisoformat took it as local time; Claude Code
/// always writes the Z).
pub fn when(stamp: &str) -> Option<f64> {
    let b = stamp.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        b[a..z].iter().all(u8::is_ascii_digit).then(|| stamp[a..z].parse().ok())?
    };
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    let mut rest = &stamp[19..];
    let mut frac = 0.0;
    if let Some(r) = rest.strip_prefix('.') {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        frac = format!("0.{}", &r[..n]).parse().ok().filter(|_| n > 0)?;
        rest = &r[n..];
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        r if r.len() >= 5 && (r.starts_with('+') || r.starts_with('-')) => {
            let digits: String = r[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let sign = if r.starts_with('-') { -1 } else { 1 };
            sign * (digits[..2].parse::<i64>().ok()? * 3600 + digits[2..].parse::<i64>().ok()? * 60)
        }
        _ => return None,
    };
    // days from 1970-01-01 to y-mo-d (Howard Hinnant's days_from_civil)
    let y = if mo <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + h * 3600 + mi * 60 + se - offset) as f64 + frac)
}

/// When the file was made: its birth time where the system keeps one, else its last status change.
#[cfg(unix)]
fn born(meta: &Metadata) -> f64 {
    meta.created().map(secs).unwrap_or_else(|_| {
        use std::os::unix::fs::MetadataExt;
        meta.ctime() as f64
    })
}

/// Windows keeps a birth time for every file.
#[cfg(windows)]
fn born(meta: &Metadata) -> f64 {
    meta.created().map(secs).unwrap_or(0.0)
}

/// (session, quarter hour, model)
type Key = (String, i64, String);

/// What's been read of one transcript.
struct Transcript {
    offset: u64,
    session: String,
    cwd: Option<String>,
    model: String,
    last_id: Option<String>,
    last_t: Option<f64>,
    born: f64,
}

#[derive(Default)]
struct Bucket {
    cwd: Option<String>,
    tokens: [i64; 4],
    turns: i64,
    active_seconds: f64,
}

/// Reads the transcripts, keeping each one's place, and adds up what's new.
pub struct Scanner {
    projects: PathBuf,
    days: u64,
    files: HashMap<PathBuf, Transcript>,
    buckets: HashMap<Key, Bucket>,
    dirty: BTreeSet<Key>,
}

impl Scanner {
    pub fn new(projects: PathBuf, days: u64) -> Self {
        Scanner { projects, days, files: HashMap::new(), buckets: HashMap::new(), dirty: BTreeSet::new() }
    }

    /// Every session's transcript and its subagents', changed in the last `days` days.
    pub fn transcripts(&self) -> Vec<PathBuf> {
        let cut = now() - (self.days * 86400) as f64;
        let mut found = Vec::new();
        let jsonl = |p: &Path| p.extension().is_some_and(|e| e == "jsonl");
        for folder in std::fs::read_dir(&self.projects).into_iter().flatten().flatten() {
            for entry in std::fs::read_dir(folder.path()).into_iter().flatten().flatten() {
                let p = entry.path();
                if jsonl(&p) {
                    found.push(p);
                } else if entry.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()) {
                    let subagents = std::fs::read_dir(p.join("subagents")).into_iter().flatten().flatten();
                    found.extend(subagents.map(|e| e.path()).filter(|p| jsonl(p)));
                }
            }
        }
        found.retain(|p| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| secs(t) >= cut));
        found
    }

    /// Reads what's new in every transcript; returns the buckets that changed, as report rows.
    pub fn scan(&mut self) -> Vec<Value> {
        for p in self.transcripts() {
            let Ok(meta) = std::fs::metadata(&p) else { continue };
            let size = meta.len();
            let mut f = match self.files.remove(&p) {
                Some(f) if size >= f.offset => f,
                _ => {
                    // new, or rewritten
                    let parent = p.parent().unwrap_or(Path::new(""));
                    let session = if parent.file_name().is_some_and(|n| n == "subagents") {
                        parent.parent().and_then(Path::file_name)
                    } else {
                        p.file_stem()
                    };
                    Transcript {
                        offset: 0,
                        session: session.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                        cwd: None,
                        model: "?".into(),
                        last_id: None,
                        last_t: None,
                        born: born(&meta) - 60.0,
                    }
                }
            };
            if size > f.offset {
                self.read(&p, &mut f, size);
            }
            self.files.insert(p, f);
        }
        let rows = std::mem::take(&mut self.dirty).into_iter().map(|k| self.row(&k)).collect();
        // a quarter past the window is never added to again; a transcript read again from the start
        // (rewritten) makes its buckets anew
        let cut = (now() - (self.days * 86400) as f64 - QUARTER) as i64;
        self.buckets.retain(|k, _| k.1 >= cut);
        rows
    }

    fn bucket(&mut self, f: &Transcript, t: f64, model: &str) -> &mut Bucket {
        let key = (f.session.clone(), (t - t.rem_euclid(QUARTER)) as i64, model.to_string());
        self.dirty.insert(key.clone());
        let b = self.buckets.entry(key).or_default();
        if b.cwd.is_none() {
            b.cwd = f.cwd.clone();
        }
        b
    }

    fn read(&mut self, p: &Path, f: &mut Transcript, size: u64) {
        let Ok(mut file) = File::open(p) else { return };
        if file.seek(SeekFrom::Start(f.offset)).is_err() {
            return;
        }
        let mut lines = BufReader::with_capacity(1 << 20, file.take(size - f.offset));
        let mut line = Vec::new();
        loop {
            line.clear();
            match lines.read_until(b'\n', &mut line) {
                // a line still being written waits for the next scan
                Ok(n) if n > 0 && line.ends_with(b"\n") => f.offset += n as u64,
                _ => return,
            }
            self.entry(f, &line[..line.len() - 1]);
        }
    }

    fn entry(&mut self, f: &mut Transcript, line: &[u8]) {
        let stamp = TIMESTAMP.captures(line).and_then(|c| std::str::from_utf8(&c[1]).ok().and_then(when));
        let Some(t) = stamp.filter(|t| *t >= f.born) else {
            return; // no time, or a fork's copy of its parent's history
        };
        if f.cwd.is_none() {
            if let Some(c) = CWD.captures(line) {
                f.cwd = Some(String::from_utf8_lossy(&c[1]).into_owned());
            }
        }
        if let Some(last) = f.last_t.filter(|last| t - last > 0.0 && t - last <= IDLE) {
            let model = f.model.clone();
            self.bucket(f, t, &model).active_seconds += t - last;
        }
        f.last_t = Some(t.max(f.last_t.unwrap_or(0.0)));
        if !USAGE.is_match(line) || !ASSISTANT.is_match(line) {
            return;
        }
        let Ok(d) = serde_json::from_slice::<Value>(line) else { return };
        let (m, u) = (&d["message"], &d["message"]["usage"]);
        let Some(model) = m["model"].as_str().filter(|m| *m != "<synthetic>") else { return };
        if d["type"] != "assistant" || !u.is_object() {
            return;
        }
        let id = m["id"].as_str();
        if id.is_some_and(|id| !id.is_empty() && f.last_id.as_deref() == Some(id)) {
            return; // the same message's next content block
        }
        f.last_id = id.map(String::from);
        f.model = model.to_string();
        let b = self.bucket(f, t, model);
        for (i, (_, theirs)) in FIELDS.iter().enumerate() {
            b.tokens[i] += u[theirs].as_i64().or_else(|| u[theirs].as_f64().map(|x| x as i64)).unwrap_or(0);
        }
        b.turns += 1;
    }

    fn row(&self, key: &Key) -> Value {
        let (session, hour, model) = key;
        let b = &self.buckets[key];
        let mut row = json!({"session_id": session, "hour": *hour as f64, "model": model, "tool": "claude",
                             "cwd": b.cwd});
        for (i, (ours, _)) in FIELDS.iter().enumerate() {
            row[*ours] = json!(b.tokens[i]);
        }
        row["turns"] = json!(b.turns);
        row["active_seconds"] = json!(b.active_seconds);
        row
    }
}

fn key_of(row: &Value) -> Key {
    let s = |k: &str| row[k].as_str().unwrap_or_default().to_string();
    (s("session_id"), row["hour"].as_f64().unwrap_or(0.0) as i64, s("model"))
}

async fn post(stream: &Stream, path: &str, body: &Value) -> Result<Reply, CallError> {
    let raw = serde_json::value::to_raw_value(body).map_err(|_| CallError::TooBig)?;
    stream.call("POST", path, &Map::new(), &BTreeMap::new(), Some(&raw)).await
}

// ------------------------------------------------------------------------------- the loop

pub struct Usage {
    pub stream: Arc<Stream>,
    pub machine: String,
    /// ~/.claude/projects
    pub projects: PathBuf,
}

impl Usage {
    pub fn start(self) {
        tokio::spawn(self.run(EVERY));
    }

    /// Every `every`: a scan on the blocking pool, then the buckets that changed, as totals, in batches.
    /// Ends when core doesn't take usage (a 404: a core from before usage tracking).
    async fn run(self, every: Duration) {
        let mut scanner = Some(Scanner::new(self.projects.clone(), DAYS));
        let mut scanning: Option<JoinHandle<(Scanner, Vec<Value>)>> = None;
        let mut pending: BTreeMap<Key, Value> = BTreeMap::new();
        loop {
            if let Some(mut s) = scanner.take() {
                scanning = Some(tokio::task::spawn_blocking(move || {
                    let started = std::time::Instant::now();
                    let rows = s.scan();
                    debug!("usage: {} changed bucket(s) in {:.1} s", rows.len(), started.elapsed().as_secs_f64());
                    (s, rows)
                }));
            }
            if let Some(job) = scanning.as_mut() {
                match tokio::time::timeout(SCAN_WAIT, job).await {
                    Ok(Ok((s, rows))) => {
                        pending.extend(rows.into_iter().map(|r| (key_of(&r), r)));
                        (scanner, scanning) = (Some(s), None);
                    }
                    Ok(Err(e)) => {
                        // a scan that failed: start over (the totals come out the same)
                        warn!("usage: a scan failed ({e}); reading the transcripts again");
                        (scanner, scanning) = (Some(Scanner::new(self.projects.clone(), DAYS)), None);
                    }
                    Err(_) => {
                        warn!("usage: still scanning after {SCAN_WAIT:?} (a read that stalls?); sending what's waiting")
                    }
                }
            }
            if !self.send(&mut pending).await {
                info!("usage: core doesn't take usage reports (404); stopping");
                return;
            }
            tokio::time::sleep(every).await;
        }
    }

    /// Sends what's waiting, in batches, and keeps what didn't go for next time. False on a 404.
    async fn send(&self, pending: &mut BTreeMap<Key, Value>) -> bool {
        let mut size = BATCH;
        while !pending.is_empty() {
            let batch: Vec<(&Key, &Value)> = pending.iter().take(size).collect();
            let rows: Vec<&Value> = batch.iter().map(|(_, r)| *r).collect();
            let body = json!({"machine": self.machine, "rows": rows});
            match post(&self.stream, "/v1/node/agent/usage", &body).await {
                Ok(r) if r.status == 404 => return false,
                Ok(r) if r.status < 300 => {
                    let sent: Vec<Key> = batch.into_iter().map(|(k, _)| k.clone()).collect();
                    for k in sent {
                        pending.remove(&k);
                    }
                }
                Err(CallError::TooBig) if size > 1 => size /= 2,
                Ok(r) => {
                    warn!("usage: core answered {}; {} row(s) wait for the next round", r.status, pending.len());
                    break;
                }
                Err(e) => {
                    warn!("usage: {e}; {} row(s) wait for the next round", pending.len());
                    break;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::Mutex;

    use crate::proto::Offer;

    /// 2030-01-01T00:00:00Z, a quarter hour's start
    const T0: f64 = 1_893_456_000.0;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-usage-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn stamp(secs: u32) -> String {
        format!("2030-01-01T{:02}:{:02}:{:02}.250Z", secs / 3600, secs / 60 % 60, secs % 60)
    }

    fn user(secs: u32, cwd: &str) -> String {
        json!({"type": "user", "timestamp": stamp(secs), "cwd": cwd, "message": {"role": "user", "content": "hi"}})
            .to_string()
            + "\n"
    }

    fn assistant(secs: u32, id: &str, model: &str, input: i64, output: i64) -> String {
        json!({"type": "assistant", "timestamp": stamp(secs), "message": {"id": id, "model": model, "role": "assistant",
               "usage": {"input_tokens": input, "output_tokens": output, "cache_read_input_tokens": 1000,
                         "cache_creation_input_tokens": 10}}})
        .to_string()
            + "\n"
    }

    fn append(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::OpenOptions::new().create(true).append(true).open(p).unwrap().write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn iso_times_parse_as_python_reads_them() {
        assert_eq!(when("2030-01-01T00:00:00Z"), Some(T0));
        assert_eq!(when("2030-01-01T00:00:00.250Z"), Some(T0 + 0.25));
        assert_eq!(when("2030-01-01T01:00:00+01:00"), Some(T0));
        assert_eq!(when("2029-12-31T19:00:00-0500"), Some(T0));
        assert_eq!(when("2030-01-01 00:00:00"), Some(T0));
        assert_eq!(when("1970-01-01T00:00:00Z"), Some(0.0));
        for junk in [
            "",
            "yesterday",
            "2030-13-01T00:00:00Z",
            "2030-01-01T00:00:00Q",
            "2030-01-01T00:00:00.Z",
            "+030-01-01T00:00:00Z",
        ] {
            assert_eq!(when(junk), None, "{junk}");
        }
    }

    #[test]
    fn a_transcript_counts_each_message_once_by_session_quarter_and_model() {
        let d = scratch("counts");
        let folder = d.join("-Users-x-scene");
        let main = folder.join("s-1.jsonl");
        let mut text = String::new();
        // a fork's copy of its parent's history: older than the file, so skipped
        text += &json!({"type": "assistant", "timestamp": "2020-01-01T00:00:00Z",
                        "message": {"id": "old", "model": "m", "usage": {"input_tokens": 99}}})
        .to_string();
        text += "\n";
        text += &user(0, "/Users/x/scene");
        text += &assistant(10, "msg-1", "claude-opus", 100, 5);
        text += &assistant(10, "msg-1", "claude-opus", 100, 5); // the same message's next block
        text += &assistant(70, "msg-2", "claude-opus", 200, 7);
        text += &assistant(80, "msg-3", "<synthetic>", 1, 1);
        text += &assistant(1000, "msg-4", "claude-haiku", 50, 2); // the next quarter, after a long gap
        text += "not json, no time\n";
        append(&main, &text);
        append(&folder.join("s-1/subagents/agent-a.jsonl"), &assistant(20, "sub-1", "claude-haiku", 7, 1));

        let mut sc = Scanner::new(d.clone(), DAYS);
        let rows = sc.scan();
        let by: HashMap<Key, &Value> = rows.iter().map(|r| (key_of(r), r)).collect();
        let at = |q: i64, model: &str| by[&("s-1".to_string(), T0 as i64 + q * 900, model.to_string())];
        assert_eq!(rows.len(), 4, "{rows:#?}");
        let opus = at(0, "claude-opus");
        assert_eq!(
            (opus["input"].as_i64(), opus["output"].as_i64(), opus["turns"].as_i64()),
            (Some(300), Some(12), Some(2))
        );
        assert_eq!((opus["cache_read"].as_i64(), opus["cache_write"].as_i64()), (Some(2000), Some(20)));
        assert_eq!(
            (&opus["cwd"], &opus["tool"], &opus["hour"]),
            (&json!("/Users/x/scene"), &json!("claude"), &json!(T0))
        );
        // working time goes to the model last used: the first 10 s to none yet ("?"), then 60 s, and the
        // synthetic line's 10 s; the 920 s gap to the next quarter is too long to count
        assert_eq!(opus["active_seconds"], 70.0);
        assert_eq!((at(0, "?")["active_seconds"].as_f64(), at(0, "?")["turns"].as_i64()), (Some(10.0), Some(0)));
        let later = at(1, "claude-haiku");
        assert_eq!(
            (later["input"].as_i64(), later["turns"].as_i64(), later["active_seconds"].as_f64()),
            (Some(50), Some(1), Some(0.0))
        );
        // the subagent's turn is its session's
        assert_eq!(
            (at(0, "claude-haiku")["input"].as_i64(), at(0, "claude-haiku")["turns"].as_i64()),
            (Some(7), Some(1))
        );

        assert!(sc.scan().is_empty(), "nothing new, nothing sent");
    }

    #[test]
    fn a_line_still_being_written_waits_for_the_next_scan() {
        let d = scratch("partial");
        let p = d.join("proj/s-2.jsonl");
        let line = assistant(5, "msg-1", "claude-opus", 40, 4);
        append(&p, &line[..line.len() / 2]);
        let mut sc = Scanner::new(d.clone(), DAYS);
        assert!(sc.scan().is_empty());
        append(&p, &line[line.len() / 2..]);
        let rows = sc.scan();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0]["input"].as_i64(), rows[0]["turns"].as_i64()), (Some(40), Some(1)));
        append(&p, &assistant(30, "msg-2", "claude-opus", 60, 6));
        let rows = sc.scan();
        assert_eq!(rows.len(), 1, "the bucket again, as its new total");
        assert_eq!((rows[0]["input"].as_i64(), rows[0]["turns"].as_i64()), (Some(100), Some(2)));
        assert_eq!(rows[0]["active_seconds"], 25.0);
    }

    #[test]
    fn only_transcripts_changed_in_the_window_are_read() {
        let d = scratch("window");
        let (fresh, stale) = (d.join("p/fresh.jsonl"), d.join("p/stale.jsonl"));
        append(&fresh, &assistant(5, "a", "m", 1, 1));
        append(&stale, &assistant(5, "b", "m", 1, 1));
        let long_ago = SystemTime::now() - Duration::from_secs((DAYS + 1) * 86400);
        File::options().write(true).open(&stale).unwrap().set_modified(long_ago).unwrap();
        let sc = Scanner::new(d.clone(), DAYS);
        assert_eq!(sc.transcripts(), vec![fresh]);
    }

    type Calls = Arc<Mutex<Vec<Value>>>;

    /// Core over the stream: each usage report's body, answered with the next status in `statuses`
    /// (200 once they run out).
    fn fake_core(stream: &Arc<Stream>, statuses: Vec<u16>) -> Calls {
        let mut frames = stream.connect_for_test();
        let calls: Calls = Arc::default();
        let (s, seen) = (stream.clone(), calls.clone());
        tokio::spawn(async move {
            let mut statuses = statuses.into_iter();
            while let Some(frame) = frames.recv().await {
                let f: Value = crate::stream::Stream::today_for_test(&frame);
                if f["t"] != "call" {
                    continue;
                }
                assert_eq!((f["method"].as_str(), f["path"].as_str()), (Some("POST"), Some("/v1/node/agent/usage")));
                seen.lock().unwrap().push(f["body"].clone());
                s.answer_for_test(f["id"].as_u64().unwrap(), statuses.next().unwrap_or(200), &json!({"recorded": 1}));
            }
        });
        calls
    }

    #[tokio::test]
    async fn reports_go_in_batches_and_what_didnt_go_waits_for_the_next_round() {
        let d = scratch("loop");
        // 2001 buckets with a turn each
        let text: String = (0..2001u32)
            .map(|i| assistant(i % 96 * 900, &format!("m{i}"), &format!("model-{}", i / 96), 1, 1))
            .collect();
        append(&d.join("proj/s-3.jsonl"), &text);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        // the first round's first batch fails, so nothing more goes that round; the next sends them all
        let calls = fake_core(&stream, vec![500]);
        let usage = Usage { stream: stream.clone(), machine: "mac-test".into(), projects: d.clone() };
        // rounds every 50 ms until the three batches are in (a loaded machine scans slowly: a fixed 2 s
        // failed there, 9 Oct), then some more, which find nothing new and so send nothing
        let run = tokio::spawn(async move { usage.run(Duration::from_millis(50)).await });
        let started = std::time::Instant::now();
        while calls.lock().unwrap().len() < 3 {
            assert!(started.elapsed() < Duration::from_secs(30), "the batches never all went");
            assert!(!run.is_finished(), "it keeps going");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!run.is_finished(), "it keeps going");
        run.abort();
        let calls = calls.lock().unwrap();
        let sizes: Vec<usize> = calls.iter().map(|b| b["rows"].as_array().unwrap().len()).collect();
        assert_eq!(sizes, [2000, 2000, 1], "nothing new after that, nothing sent");
        assert_eq!(calls[0]["machine"], "mac-test");
        let sent: BTreeSet<Key> =
            calls[1..].iter().flat_map(|b| b["rows"].as_array().unwrap().iter().map(key_of)).collect();
        assert_eq!(sent.len(), 2001, "every bucket once");
    }

    #[tokio::test]
    async fn a_core_without_usage_reports_stops_the_loop() {
        let d = scratch("404");
        append(&d.join("proj/s-4.jsonl"), &assistant(5, "a", "m", 1, 1));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let calls = fake_core(&stream, vec![404]);
        let usage = Usage { stream: stream.clone(), machine: "mac-test".into(), projects: d.clone() };
        tokio::time::timeout(Duration::from_secs(5), usage.run(Duration::from_millis(50)))
            .await
            .expect("stops on a 404");
        assert_eq!(calls.lock().unwrap().len(), 1);
    }
}
