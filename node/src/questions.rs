//! Agents' questions as cards (MB-259): when a resident session is `blocked` (its Claude Code hooks say so,
//! status.rs), the node reads the question on its screen
//! (for the card's options: what it asks and its answers) and sends it to core (`POST /v1/node/questions`, naming the
//! agent: it has one session), which posts it in the thread the agent is at work in, with a button
//! per option. A tap comes back as `session.answer`, and
//! the node chooses that option on screen. When the session stops asking, the node tells core the
//! question's gone (`PATCH /v1/node/questions/{id}`).
//!
//! - **Reading a question:** Claude Code's dialogs are a menu (the chosen option marked `❯`, the
//!   others lined up under it, numbered or not) under the question's text, often below a rule. The
//!   node takes the menu's options and the text above it (to the rule, at most 20 lines). A screen
//!   without a menu has nothing to tap, so it isn't sent (core takes 1 to 12 options). A question
//!   is sent once it reads the same twice in a row, so a dialog still drawing isn't.
//! - **Answering** moves the choice with the arrow keys and presses Enter, only if the same question
//!   is still on screen and the key is one of its options: an old answer is never pressed into a new
//!   dialog, and core can't type anything else this way. One answer per question, ever: it's taken
//!   before the screen is read again, so two at once can't both be typed.
//! - **Off unless this machine says so** (`questions = true` in node-allow.toml, read every time):
//!   cards carry what's on screen to core, and an answer approves what the agent asked
//!   (shipwright's review, B5). Options that would stop it asking again ("don't ask again", "allow
//!   all") are never on a card and never answered from the apps.
//! - "The same question" is the whole dialog (to its rule, every option in full), compared by a
//!   hash, not the shortened text a card shows.
//! - The trust question Claude Code asks at start isn't sent: the waker deals with it.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, value::to_raw_value, Map, Value};
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use crate::jobparams;
use crate::jobs::{self, Outcome};
use crate::proto::Command;
use crate::sessions::{self, Sessions, State};
use crate::signed::{self, Here, Nonces};
use crate::stream::Stream;
use crate::types::pointman::v1::{QuestionRef, SessionAnswerParams, SessionAnswerResult};
use crate::wakes::Allow;

/// The command kinds this module answers.
pub const KINDS: [&str; 1] = ["session.answer"];

pub fn is_question_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// The most of a question's text sent.
pub const MAX_TEXT: usize = 2000;
/// The most options a card gets.
pub const MAX_OPTIONS: usize = 9;
/// The most an option's label holds.
pub const MAX_LABEL: usize = 200;

/// One option: its key (its place, from 1) and what it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub key: String,
    pub label: String,
    /// One that stops the agent asking again: never on a card, never answered from the apps.
    pub hidden: bool,
}

/// An option that would stop the agent asking again ("Yes, and don't ask again for …", "Yes, allow
/// all edits during this session"): a person chooses that at the machine, never with a tap.
pub fn stops_asking(label: &str) -> bool {
    let l = label.to_lowercase().replace('’', "'");
    ["don't ask again", "do not ask again", "allow all", "always allow"].iter().any(|p| l.contains(p))
}

/// A question read off a screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    /// `permission` (Claude Code asking to go ahead) or `question`.
    pub kind: &'static str,
    pub text: String,
    pub options: Vec<Choice>,
    /// Which option is chosen on screen now (its index).
    pub focus: Option<usize>,
    /// The whole dialog's hash, whichever option is chosen.
    pub digest: String,
}

impl Asked {
    /// The same question (whichever option is chosen on screen): the whole dialog, not the card's text.
    pub fn same(&self, other: &Asked) -> bool {
        self.kind == other.kind && self.digest == other.digest
    }

    /// The options a card shows.
    pub fn card_options(&self) -> Vec<&Choice> {
        self.options.iter().filter(|c| !c.hidden).collect()
    }

    /// The keys that choose `key` from where the choice is now: arrows, then Enter.
    pub fn keys_for(&self, key: &str) -> Option<Vec<&'static str>> {
        let want = self.options.iter().position(|c| c.key == key)?;
        let at = self.focus?;
        let mut keys = vec![if want > at { "down" } else { "up" }; want.abs_diff(at)];
        keys.push("enter");
        Some(keys)
    }
}

/// A line without a box's sides (`│`), trailing spaces gone.
fn unboxed(line: &str) -> &str {
    let t = line.trim_end();
    let t = t.strip_suffix('│').map(str::trim_end).unwrap_or(t);
    let lead = t.len() - t.trim_start().len();
    match t[lead..].strip_prefix('│') {
        Some(rest) => rest,
        None => t,
    }
}

/// Claude Code's countdown on an unattended ask ("⚠ Claude Code will automatically block this request in 0:33"). It
/// changes every second, so it's no part of the question: kept in, each tick read as a new one and got its own card
/// (MB-844, as MB-480). Its clock can be followed by more words: since early November it reads "… in 1:58, to avoid
/// holding up an unattended session", and a check for the clock at the line's end missed every tick (37 cards in 85 s,
/// James, 1018 [34788]).
fn is_countdown(line: &str) -> bool {
    let t = line.trim();
    if !t.to_lowercase().contains("will automatically") {
        return false;
    }
    let digits = |x: &str, n: usize| !x.is_empty() && x.len() <= n && x.chars().all(|c| c.is_ascii_digit());
    t.match_indices(" in ").any(|(i, _)| {
        let clock =
            t[i + 4..].split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | ';' | ')')).next().unwrap_or("");
        clock.split_once(':').is_some_and(|(m, s)| digits(m, 3) && s.len() == 2 && digits(s, 2))
    })
}

/// The most lines one countdown takes when it wraps: its line is about 100 characters, so 6 hold it in a session down to
/// about 20 columns.
const COUNTDOWN_LINES: usize = 6;

/// The screen's lines without Claude Code's countdown, however it wraps. A session narrower than its line splits it (at
/// 60 columns: "… block this request in" and "1:58, to avoid holding up an unattended session"), and neither part is a
/// countdown alone, so each tick read as a new ask again (MB-862). A countdown here is the fewest lines in a row, with
/// no blank between, that are one when joined. Only its lines go: the rest of the dialog is still compared in full, so
/// a new ask that differs only in a time ("… at 10:30") is still a new one, and an old answer isn't typed into it.
fn without_countdowns<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let joined = |from: usize, to: usize| lines[from..=to].iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let end = (i..lines.len().min(i + COUNTDOWN_LINES))
            .take_while(|&j| !lines[j].trim().is_empty())
            .find(|&j| is_countdown(&joined(i, j)));
        match end {
            // one that starts on a later line is found from there: this line is no part of it
            Some(j) if j == i || !is_countdown(&joined(i + 1, j)) => i = j + 1,
            _ => {
                out.push(lines[i]);
                i += 1;
            }
        }
    }
    out
}

fn indent(line: &str) -> usize {
    line.chars().take_while(|c| c.is_whitespace()).count()
}

/// A rule across the screen (`────`, `╭───╮`, `----`): where a dialog starts.
fn is_rule(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() >= 3 && t.chars().all(|c| "─━═-╭╮╰╯┌┐└┘┄┈ ".contains(c))
}

/// `❯ text` (or `›`, `>`): the chosen option. Its text's column, and the text.
fn focused(line: &str) -> Option<(usize, &str)> {
    let lead = indent(line);
    let rest: &str = &line[line.char_indices().nth(lead).map(|(i, _)| i).unwrap_or(line.len())..];
    let mut chars = rest.chars();
    let marker = chars.next()?;
    if !matches!(marker, '❯' | '›' | '>') {
        return None;
    }
    let after = chars.as_str();
    let text = after.trim_start();
    if text.is_empty() || !after.starts_with(char::is_whitespace) {
        return None;
    }
    Some((lead + 1 + (after.chars().count() - text.chars().count()), text))
}

/// `2. Yes` (or `2) Yes`): its number and the rest.
fn numbered(text: &str) -> Option<(usize, &str)> {
    let digits = text.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    let n: usize = text[..digits].parse().ok()?;
    let rest = text[digits..].strip_prefix(['.', ')'])?;
    rest.starts_with(' ').then(|| (n, rest.trim_start()))
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max - 1).collect::<String>() + "…"
    }
}

fn digest_of<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"\n");
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Lines as text: their common indent gone, runs of blank lines as one, none at either end.
fn as_text(lines: &[&str]) -> String {
    let common = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| indent(l)).min().unwrap_or(0);
    let mut out: Vec<String> = Vec::new();
    for l in lines {
        if l.trim().is_empty() {
            if out.last().is_some_and(|x| !x.is_empty()) {
                out.push(String::new());
            }
        } else {
            out.push(l.chars().skip(common).collect::<String>().trim_end().to_string());
        }
    }
    while out.last().is_some_and(|x| x.is_empty()) {
        out.pop();
    }
    cut(&out.join("\n"), MAX_TEXT)
}

/// The question on a blocked session's screen.
pub fn read_question(screen: &str) -> Asked {
    let lines: Vec<&str> = without_countdowns(&screen.lines().map(unboxed).collect::<Vec<_>>());
    // no menu: the screen's last lines, as text
    let text_alone = || {
        let shown: Vec<&str> = lines.iter().rev().filter(|l| !l.trim().is_empty()).take(15).copied().collect();
        let shown: Vec<&str> = shown.into_iter().rev().collect();
        Asked { kind: "question", text: as_text(&shown), options: vec![], focus: None, digest: digest_of(shown) }
    };
    let Some(f) = lines.iter().rposition(|l| focused(l).is_some()) else { return text_alone() };
    let (col, first) = focused(lines[f]).unwrap();
    let numbered_menu = numbered(first).is_some();
    // the menu's rows around the chosen one: (line, its text), continuation lines joined on
    let option_at = |i: usize| -> Option<&str> {
        let l = lines[i];
        if i == f {
            return Some(first);
        }
        (indent(l) == col && !l.trim().is_empty()).then(|| l.trim_start())
    };
    let mut start = f;
    while start > 0 {
        let l = lines[start - 1];
        if l.trim().is_empty() || indent(l) < col {
            break;
        }
        if indent(l) == col && numbered_menu && numbered(l.trim_start()).is_none() {
            break;
        }
        start -= 1;
    }
    // the first row is an option, not a continuation
    while start < f && option_at(start).is_none() {
        start += 1;
    }
    let mut end = f + 1;
    while end < lines.len() {
        let l = lines[end];
        if l.trim().is_empty() || indent(l) < col {
            break;
        }
        if indent(l) == col && numbered_menu && numbered(l.trim_start()).is_none() {
            break;
        }
        end += 1;
    }
    let mut rows: Vec<(String, bool)> = Vec::new(); // (label, is the chosen one)
    for (i, line) in lines.iter().enumerate().take(end).skip(start) {
        match option_at(i) {
            Some(text) => rows.push((text.to_string(), i == f)),
            None => {
                if let Some(last) = rows.last_mut() {
                    last.0.push(' ');
                    last.0.push_str(line.trim());
                }
            }
        }
    }
    if rows.len() < 2 {
        return text_alone(); // one `> line` is a quote, not a menu
    }
    let mut options = Vec::new();
    let mut focus = None;
    for (n, (label, chosen)) in rows.iter().enumerate().take(MAX_OPTIONS) {
        let label = match numbered(label) {
            Some((_, rest)) if numbered_menu => rest,
            _ => label.as_str(),
        };
        let label = label.trim();
        options.push(Choice { key: (n + 1).to_string(), label: cut(label, MAX_LABEL), hidden: stops_asking(label) });
        if *chosen {
            focus = Some(n);
        }
    }
    // the question: what's above the menu, up to a rule (at most 20 lines)
    let mut top = start;
    while top > 0 && start - top < 20 && !is_rule(lines[top - 1]) {
        top -= 1;
    }
    let text = as_text(&lines[top..start]);
    let lower = text.to_lowercase();
    let kind = if lower.contains("do you want to") || lower.contains("permission") { "permission" } else { "question" };
    // the same question: the whole dialog, from its rule (however far up) to its last option, every
    // line in full, the chosen option's marker left out
    let mut first_line = start;
    while first_line > 0 && !is_rule(lines[first_line - 1]) {
        first_line -= 1;
    }
    let whole: Vec<String> = (first_line..end)
        .map(|i| if i == f { format!("{}{}", " ".repeat(col), first) } else { lines[i].to_string() })
        .collect();
    let digest = digest_of(whole.iter().map(String::as_str).chain(rows.iter().skip(MAX_OPTIONS).map(|r| r.0.as_str())));
    Asked { kind, text, options, focus, digest }
}

// ------------------------------------------------------------------------------- the watcher

/// A question sent to core (or being sent).
struct Sent {
    serial: u64,
    pane: String,
    asked: Asked,
    /// Core's id, once it answered.
    id: Option<String>,
    sending: bool,
    answered: bool,
    /// An answer being typed now: no other one starts.
    answering: bool,
    /// When sending last failed: tried again after a while.
    failed_at: Option<Instant>,
    retry_after: Duration,
}

pub struct Questions {
    stream: Arc<Stream>,
    sessions: Arc<Sessions>,
    /// node-allow.toml: `questions = true` switches this on.
    allow_file: PathBuf,
    /// This machine's name, which a signed answer names.
    machine: String,
    nonces: Arc<Nonces>,
    /// The devices that joined the network (joined.rs).
    joined: Arc<crate::joined::Joined>,
    poll: Duration,
    /// By handle: an agent has one session.
    sent: Mutex<HashMap<String, Sent>>,
    serial: AtomicU64,
    /// What sessions' hooks say: told when an answer's typed (the session carries on, or stops at no).
    status: std::sync::OnceLock<Arc<crate::status::Status>>,
}

impl Questions {
    pub fn new(
        stream: Arc<Stream>,
        sessions: Arc<Sessions>,
        allow_file: PathBuf,
        machine: String,
        nonces: Arc<Nonces>,
        joined: Arc<crate::joined::Joined>,
        poll: Duration,
    ) -> Arc<Self> {
        Arc::new(Questions {
            stream,
            sessions,
            allow_file,
            machine,
            nonces,
            joined,
            poll,
            sent: Mutex::default(),
            serial: AtomicU64::new(0),
            status: std::sync::OnceLock::new(),
        })
    }

    pub fn set_status(&self, status: Arc<crate::status::Status>) {
        let _ = self.status.set(status);
    }

    /// Whether this machine sends questions to the apps now (the file's read every time).
    fn allowed(&self) -> bool {
        Allow::load(&self.allow_file).map(|a| a.questions).unwrap_or(false)
    }

    /// Looks at the resident sessions while the node takes `session.answer`.
    pub async fn watch(self: Arc<Self>) {
        // a question read once, waiting to read the same again
        let mut seen: HashMap<String, (String, Asked)> = HashMap::new();
        loop {
            tokio::time::sleep(self.poll).await;
            if !self.stream.takes("session.answer") {
                continue;
            }
            if !self.allowed() {
                // switched off: what was sent is gone, and nothing more goes
                let keys: Vec<String> = self.sent.lock().unwrap().keys().cloned().collect();
                for k in keys {
                    self.end(&k);
                }
                seen.clear();
                continue;
            }
            let views = match self.sessions.views().await {
                Ok(v) => v,
                Err(e) => {
                    debug!("questions: {e}");
                    continue;
                }
            };
            let mut blocked: HashMap<String, (String, Asked)> = HashMap::new();
            for v in views.iter().filter(|v| v.state == State::Blocked) {
                let Ok(screen) = self.sessions.screen(&v.pane, false).await else { continue };
                if sessions::startup_question(&screen).is_some() {
                    continue;
                }
                let asked = read_question(&screen);
                if asked.card_options().is_empty() {
                    debug!("@{} is blocked with nothing on screen to tap: not sent", v.handle);
                    continue;
                }
                blocked.insert(v.handle.clone(), (v.pane.clone(), asked));
            }
            // what's no longer asked is gone
            let ended: Vec<String> = {
                let sent = self.sent.lock().unwrap();
                sent.iter()
                    .filter(|(k, s)| blocked.get(*k).is_none_or(|(pane, a)| *pane != s.pane || !a.same(&s.asked)))
                    .map(|(k, _)| k.clone())
                    .collect()
            };
            for k in ended {
                self.end(&k);
            }
            seen.retain(|k, _| blocked.contains_key(k));
            for (k, (pane, asked)) in blocked {
                let again = seen.get(&k).is_some_and(|(p, a)| *p == pane && a.same(&asked));
                let action = {
                    let sent = self.sent.lock().unwrap();
                    match sent.get(&k) {
                        Some(s) if s.id.is_none() && !s.sending => {
                            s.failed_at.is_some_and(|t| t.elapsed() >= s.retry_after).then_some(true)
                        }
                        Some(_) => None,
                        None => again.then_some(false),
                    }
                };
                match action {
                    Some(retry) => self.send(&k, &pane, asked.clone(), retry),
                    None => {
                        seen.insert(k, (pane, asked));
                    }
                }
            }
        }
    }

    /// Sends a question to core; its id comes back into `sent`.
    fn send(self: &Arc<Self>, handle: &str, pane: &str, asked: Asked, retry: bool) {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        {
            let mut sent = self.sent.lock().unwrap();
            if retry {
                if let Some(s) = sent.get_mut(handle) {
                    s.sending = true;
                    s.serial = serial;
                }
            } else {
                sent.insert(
                    handle.to_string(),
                    Sent {
                        serial,
                        pane: pane.to_string(),
                        asked: asked.clone(),
                        id: None,
                        sending: true,
                        answered: false,
                        answering: false,
                        failed_at: None,
                        retry_after: Duration::from_secs(30),
                    },
                );
            }
        }
        let options: Vec<Value> =
            asked.card_options().iter().map(|c| json!({"key": c.key, "label": c.label})).collect();
        let body = json!({"handle": handle, "pane": pane, "kind": asked.kind, "text": asked.text, "options": options});
        let me = self.clone();
        let handle = handle.to_string();
        tokio::spawn(async move {
            let raw = to_raw_value(&body).expect("always encodes");
            let reply = me.stream.call("POST", "/v1/node/questions", &Map::new(), &BTreeMap::new(), Some(&raw)).await;
            let (id, status) = match &reply {
                Ok(r) if r.status < 300 => {
                    let v: Value = r.body.as_ref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
                    (v["id"].as_str().map(str::to_string), r.status)
                }
                Ok(r) => (None, r.status),
                Err(e) => (None, e.status()),
            };
            let stale = {
                let mut sent = me.sent.lock().unwrap();
                match sent.get_mut(&handle) {
                    Some(s) if s.serial == serial => {
                        s.sending = false;
                        match &id {
                            Some(id) => {
                                s.id = Some(id.clone());
                                s.failed_at = None;
                                info!("@{handle} is asking ({}): card {id}", s.asked.kind);
                            }
                            None => {
                                s.failed_at = Some(Instant::now());
                                // one core refused (or doesn't have yet) is sent again rarely
                                s.retry_after = if (400..500).contains(&status) {
                                    Duration::from_secs(300)
                                } else {
                                    Duration::from_secs(30)
                                };
                                if status == 404 {
                                    debug!("core doesn't take questions yet (404)");
                                } else {
                                    warn!("sending @{handle}'s question to core: {status}");
                                }
                            }
                        }
                        false
                    }
                    // gone (or asked anew) while it was being sent
                    _ => true,
                }
            };
            if let (true, Some(id)) = (stale, id) {
                me.gone(&id);
            }
        });
    }

    /// A question that's no longer on screen: core hears it's gone, unless it was answered here.
    fn end(&self, handle: &str) {
        let Some(s) = self.sent.lock().unwrap().remove(handle) else { return };
        match (&s.id, s.answered) {
            (Some(id), false) => {
                info!("@{handle} isn't asking any more: card {id} gone");
                self.gone(id);
            }
            _ => debug!("@{handle}: question over"),
        }
    }

    fn gone(&self, id: &str) {
        let stream = self.stream.clone();
        let path = format!("/v1/node/questions/{id}");
        tokio::spawn(async move { jobs::patch(&stream, &path, &json!({"state": "gone"}), &path).await });
    }

    /// One `session.answer`: the option chosen on screen, or failed with why (core opens the card again).
    pub async fn answer(&self, cmd: &Command) -> Outcome {
        let chosen = match jobparams::params::<SessionAnswerParams>(&cmd.params) {
            Ok(p) => self.choose(&p).await,
            Err(e) => Err(format!("session.answer's params: {e}")),
        };
        match chosen {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(jobparams::value(&result)) },
            Err(why) => {
                warn!("session.answer not typed: {why}");
                Outcome { status: "failed", message: why, result: None }
            }
        }
    }

    async fn choose(&self, p: &SessionAnswerParams) -> Result<(String, SessionAnswerResult), String> {
        let allow = Allow::load(&self.allow_file).ok().filter(|a| a.questions).ok_or_else(|| {
            "this machine doesn't take answers from the apps: questions = true in its node-allow.toml".to_string()
        })?;
        let id = p.question.as_option().map(|q| q.id.as_str()).ok_or("no question")?;
        let handle = p.agent.name.clone();
        let key = Some(p.key.as_str()).filter(|k| !k.is_empty()).ok_or("no key")?;
        let k = handle.clone();
        // signed by a device pinned here (MB-269), for this question, pane and option
        let signer = match p.signed.as_option().map(jobparams::value) {
            Some(signed) => {
                let devices = self.joined.devices(&signed, &allow).await;
                let here = Here { machine: &self.machine, workspace: allow.workspace.as_deref(), devices: &devices };
                let v = signed::verify(&signed, "session.answer", &here, &self.nonces)?;
                let pane = self.sent.lock().unwrap().get(&k).map(|s| s.pane.clone());
                v.matches(&[("question", json!(id)), ("pane", json!(pane)), ("key", json!(key))])?;
                Some(v.device.fingerprint)
            }
            None if allow.requires("answer") => {
                return Err("this machine takes an answer only when one of your devices signs it".into())
            }
            None => None,
        };
        // taken now, before anything's awaited: a second answer finds it taken
        let (pane, asked) = {
            let mut sent = self.sent.lock().unwrap();
            let s = sent
                .get_mut(&k)
                .filter(|s| s.id.as_deref() == Some(id))
                .ok_or_else(|| format!("question {id} isn't open on this node (@{handle})"))?;
            if s.answered || s.answering {
                return Err(format!("question {id} was answered already"));
            }
            if let Some(given) = p.pane.as_deref() {
                if given != s.pane {
                    return Err(format!("question {id} is in pane {}, not {given}", s.pane));
                }
            }
            match s.asked.options.iter().find(|c| c.key == key) {
                None => return Err(format!("{key:?} isn't one of question {id}'s options")),
                Some(c) if c.hidden => {
                    return Err(format!("{key:?} would stop it asking: that's chosen at the machine"))
                }
                Some(_) => {}
            }
            s.answering = true;
            (s.pane.clone(), s.asked.clone())
        };
        let typed = self.type_answer(&handle, &pane, &asked, key).await;
        if let Some(s) = self.sent.lock().unwrap().get_mut(&k) {
            s.answering = false;
            s.answered = typed.is_ok();
        }
        typed?;
        let label = asked.options.iter().find(|c| c.key == key).map(|c| c.label.clone()).unwrap_or_default();
        if let Some(status) = self.status.get() {
            // no hook says the dialog went: a yes carries on, a no ends the turn at the prompt
            status.answered(&handle, label.trim_start().to_lowercase().starts_with("no"));
        }
        let by = signer.map(|f| format!(", signed by {f}")).unwrap_or_default();
        info!("question {id}: option {key} chosen for @{handle} (pane {pane}){by}");
        let chosen = SessionAnswerResult {
            question: QuestionRef { id: id.to_string(), ..Default::default() }.into(),
            key: key.to_string(),
            label: label.clone(),
            ..Default::default()
        };
        Ok((format!("chose \"{}\" for @{handle}", cut(&label, 80)), chosen))
    }

    /// The keys that choose `key`, right after checking it's still asking, the same question.
    async fn type_answer(&self, handle: &str, pane: &str, asked: &Asked, key: &str) -> Result<(), String> {
        if self.sessions.pane_state(pane).await != State::Blocked {
            return Err(format!("@{handle} isn't asking any more"));
        }
        let now = read_question(&self.sessions.screen(pane, false).await?);
        if !now.same(asked) {
            return Err("the question on screen changed: nothing was typed".into());
        }
        let keys = now.keys_for(key).ok_or("which option is chosen on screen isn't clear: nothing was typed")?;
        self.sessions.send_keys(pane, &keys).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code's permission dialog, as it draws it.
    const BASH: &str = "⏺ Checking the CLI's login.

────────────────────────────────────────────────────────────────────────────────
 Bash command

   gh auth status
   Check GitHub CLI authentication status

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don't ask again for gh auth status commands in
      /Users/james/Documents/message-board
   3. No, and tell Claude what to do differently (esc)

";

    #[test]
    fn a_permission_dialog() {
        let a = read_question(BASH);
        assert_eq!(a.kind, "permission");
        assert_eq!(
            a.text,
            "Bash command\n\n  gh auth status\n  Check GitHub CLI authentication status\n\nDo you want to proceed?"
        );
        let labels: Vec<&str> = a.options.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Yes",
                "Yes, and don't ask again for gh auth status commands in /Users/james/Documents/message-board",
                "No, and tell Claude what to do differently (esc)"
            ]
        );
        assert_eq!(a.options.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        // "don't ask again" is never on a card (shipwright's review, B5), but still counted when moving
        assert_eq!(a.options.iter().map(|c| c.hidden).collect::<Vec<_>>(), [false, true, false]);
        assert_eq!(a.card_options().iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["1", "3"]);
        assert_eq!(a.focus, Some(0));
        assert_eq!(a.keys_for("1").unwrap(), ["enter"]);
        assert_eq!(a.keys_for("3").unwrap(), ["down", "down", "enter"]);
        assert!(a.keys_for("4").is_none());
    }

    #[test]
    fn a_boxed_dialog_with_the_choice_moved() {
        let boxed = "╭──────────────────────────────╮
│ Edit file                    │
│ Do you want to make this     │
│ edit to main.rs?             │
│   1. Yes                     │
│ ❯ 2. Yes, allow all edits    │
│   3. No (esc)                │
╰──────────────────────────────╯";
        let a = read_question(boxed);
        assert_eq!((a.kind, a.text.as_str()), ("permission", "Edit file\nDo you want to make this\nedit to main.rs?"));
        assert_eq!(a.options.len(), 3);
        assert_eq!(a.focus, Some(1));
        assert_eq!(a.keys_for("1").unwrap(), ["up", "enter"]);
        // the same question whichever option is chosen; not the same once anything else differs
        let moved = read_question(&boxed.replace("│ ❯ 2.", "│   2.").replace("│   1.", "│ ❯ 1."));
        assert!(moved.same(&a) && moved.focus == Some(0));
        assert!(!read_question(BASH).same(&a));
    }

    #[test]
    fn a_question_with_descriptions_and_a_footer() {
        let q = "⏺ I'll ask first.

 ☐ Colour

Which colour should the button be?

❯ 1. Red
     Warm, stands out
  2. Blue
     Calm, matches the header
  3. Type something.

  Enter to select · ↑/↓ to navigate · Esc to cancel";
        let a = read_question(q);
        assert_eq!(a.kind, "question");
        assert_eq!(a.text, "⏺ I'll ask first.\n\n ☐ Colour\n\nWhich colour should the button be?");
        let labels: Vec<&str> = a.options.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Red Warm, stands out", "Blue Calm, matches the header", "Type something."]);
    }

    #[test]
    fn an_unnumbered_menu() {
        let q = " Quick safety check\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel";
        let a = read_question(q);
        let labels: Vec<&str> = a.options.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["No, exit", "Yes, I trust this folder"]);
        assert_eq!((a.focus, a.text.as_str()), (Some(0), "Quick safety check"));
        assert_eq!(a.keys_for("2").unwrap(), ["down", "enter"]);
    }

    #[test]
    fn no_menu_is_text_alone() {
        let a = read_question("line one\n\n  line two\n\n\n");
        assert_eq!((a.kind, a.text.as_str(), a.options.len(), a.focus), ("question", "line one\n  line two", 0, None));
        assert!(a.keys_for("1").is_none());
        // a `>` inside text isn't a menu, nor is one quoted line
        assert!(read_question("a > b\nx>y").options.is_empty());
        assert!(read_question("> fix the bug\n\n⏺ On it.").options.is_empty());
    }

    #[test]
    fn options_that_stop_it_asking() {
        for l in [
            "Yes, and don't ask again for ls",
            "Yes, and don’t ask again",
            "Yes, allow all edits during this session",
            "Always allow",
        ] {
            assert!(stops_asking(l), "{l}");
        }
        for l in ["Yes", "No, and tell Claude what to do differently (esc)", "Allow once"] {
            assert!(!stops_asking(l), "{l}");
        }
    }

    /// The same question is the whole dialog: two edits that differ only above the card's 20 lines
    /// aren't the same, though their cards read alike (shipwright's review, B5).
    #[test]
    fn the_same_question_is_the_whole_dialog() {
        let dialog = |first: &str| {
            let diff: String = (0..30).map(|n| format!("   {n} line\n")).collect();
            format!("────────\n Edit file\n   {first}\n{diff} Do you want to make this edit?\n ❯ 1. Yes\n   2. No\n")
        };
        let (a, b) = (read_question(&dialog("rm -rf build")), read_question(&dialog("rm -rf ~")));
        assert_eq!(a.text, b.text, "the card's text is cut to 20 lines");
        assert!(!a.same(&b));
        assert!(a.same(&read_question(&dialog("rm -rf build"))));
        // and a label cut short on the card still counts in full
        let long = |end: &str| format!(" Q?\n ❯ 1. {}{end}\n   2. No\n", "y".repeat(300));
        assert!(!read_question(&long("a")).same(&read_question(&long("b"))));
    }

    /// Claude Code's countdown under an unattended ask is no part of the question: two ticks are one ask, with one
    /// card, and the card doesn't show it (MB-844).
    #[test]
    fn the_countdown_is_no_part_of_the_question() {
        let tick = |left: &str| {
            let line = format!(" ⚠ Claude Code will automatically block this request in {left}");
            BASH.replace(" ❯ 1. Yes", &format!("{line}\n ❯ 1. Yes"))
        };
        let (a, b) = (read_question(&tick("0:33")), read_question(&tick("0:31")));
        assert!(a.same(&b), "one ask, whatever the countdown says");
        assert!(a.same(&read_question(BASH)));
        assert_eq!(a.text, read_question(BASH).text);
        assert!(!a.text.contains("automatically"), "{}", a.text);
        assert_eq!(a.options.len(), 3);
        // a line that only mentions it isn't one
        assert!(!is_countdown("It will automatically retry in a minute"));
        assert!(!is_countdown("It will automatically retry in a minute, at 10:30"));
        assert!(is_countdown("  ⚠ Claude Code will automatically block this request in 1:05."));
    }

    /// Since early November the countdown goes on after its clock ("… in 1:58, to avoid holding up an unattended
    /// session"): still one ask, one card, whatever it says (James, 1018 [34788]: 37 cards for one ask).
    #[test]
    fn the_countdown_with_words_after_its_clock_is_no_part_of_the_question() {
        let tick = |left: &str| {
            let line = format!(" ⚠ Claude Code will automatically block this request in {left}, to avoid holding up an unattended session");
            BASH.replace(" ❯ 1. Yes", &format!("{line}\n ❯ 1. Yes"))
        };
        let (a, b) = (read_question(&tick("1:58")), read_question(&tick("0:33")));
        assert!(a.same(&b), "one ask, whatever the countdown says");
        assert!(a.same(&read_question(BASH)));
        assert!(!a.text.contains("automatically"), "{}", a.text);
        assert!(is_countdown(
            " ⚠ Claude Code will automatically block this request in 1:29, to avoid holding up an unattended session"
        ));
    }

    /// In a session narrower than the countdown's line it wraps: at 60 columns between "in" and its clock, at 30 between
    /// "will" and "automatically" too. Two ticks are still one ask, with one card (MB-862).
    #[test]
    fn a_wrapped_countdown_is_no_part_of_the_question() {
        let tick = |lines: Vec<String>| {
            let lines: Vec<String> = lines.iter().map(|l| format!(" {l}")).collect();
            BASH.replace(" ❯ 1. Yes", &format!("{}\n ❯ 1. Yes", lines.join("\n")))
        };
        let at_60 = |left: &str| {
            tick(vec![
                "⚠ Claude Code will automatically block this request in".into(),
                format!("{left}, to avoid holding up an unattended session"),
            ])
        };
        let (a, b) = (read_question(&at_60("1:58")), read_question(&at_60("0:33")));
        assert!(a.same(&b), "one ask, whatever the countdown says");
        assert!(a.same(&read_question(BASH)));
        assert_eq!(a.text, read_question(BASH).text, "the question's own lines are all kept");
        assert_eq!(a.options.len(), 3);

        let at_30 = |left: &str| {
            tick(vec![
                "⚠ Claude Code will".into(),
                "automatically block this".into(),
                format!("request in {left}, to avoid"),
                "holding up an unattended".into(),
                "session".into(),
            ])
        };
        let (a, b) = (read_question(&at_30("1:58")), read_question(&at_30("0:33")));
        assert!(a.same(&b), "one ask, whatever the countdown says");
        assert!(!a.text.contains("automatically") && !a.text.contains("1:58"), "{}", a.text);
        assert!(a.text.contains("Do you want to proceed?"), "{}", a.text);
        assert_eq!(a.options.len(), 3);

        // lines that only mention it aren't one, and a blank line ends a countdown
        let not = |lines: Vec<String>| read_question(&tick(lines)).text;
        assert!(not(vec!["It will automatically retry".into(), "in a minute".into()]).contains("in a minute"));
        let apart =
            not(vec!["Claude Code will automatically block this request in".into(), String::new(), "1:58".into()]);
        assert!(apart.contains("1:58"), "{apart}");
    }

    /// A new ask that differs from the last only in a time is still a new one: no old answer is typed into it.
    #[test]
    fn an_ask_that_differs_only_in_a_time_is_a_new_one() {
        let at =
            |time: &str| read_question(&BASH.replace("gh auth status\n", &format!("gh run list --created {time}\n")));
        assert!(!at("10:30").same(&at("11:45")));
    }

    /// The fixture's answer, through its message: its signature is checked as signed (no device is pinned here), and
    /// unsigned, its question and agent are looked for here.
    #[tokio::test]
    async fn the_fixtures_answer() {
        let d = std::env::temp_dir().join(format!("pointman-questions-fixture-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("allow.toml"), "questions = true\n").unwrap();
        let stream = Stream::with_wait(Duration::from_millis(20), crate::proto::Offer::default());
        let sessions = Sessions::new(sessions::Options {
            state_dir: d.clone(),
            exe: "pointman-node".into(),
            node_exe: "pointman-node".into(),
            shell: "/bin/sh".into(),
            settle: Duration::from_secs(1),
            alone: Duration::from_secs(5),
            starts_within: crate::sessions::STARTS_WITHIN,
        });
        let q = Questions::new(
            stream,
            sessions,
            d.join("allow.toml"),
            "studio".into(),
            Arc::default(),
            crate::joined::Joined::none(),
            Duration::from_millis(50),
        );
        let mut params = crate::jobs::fixture("session.answer")["params"].clone();
        let cmd =
            |today: Value| Command {
                id: 4,
                kind: "session.answer".into(),
                params: crate::jobs::wire("session.answer", &today),
                machine: None,
                created_at: None,
                created_by: None,
            };
        let out = q.answer(&cmd(params.clone())).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.contains("no device pinned"), "{}", out.message);
        params.as_object_mut().unwrap().remove("signed");
        let out = q.answer(&cmd(params)).await;
        assert_eq!(out.message, "question q_301 isn't open on this node (@scene)");
        let out = q.answer(&cmd(json!({"question": "q_301", "handle": "scene"}))).await;
        assert_eq!(out.message, "no key");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn long_text_and_labels_are_cut() {
        let long = format!("{}\n❯ 1. {}\n  2. no", "x".repeat(5000), "y".repeat(500));
        let a = read_question(&long);
        assert_eq!(a.text.chars().count(), MAX_TEXT);
        assert_eq!(a.options[0].label.chars().count(), MAX_LABEL);
        let many: String = (1..=12).map(|n| format!("{} {n}. o{n}\n", if n == 1 { "❯" } else { " " })).collect();
        assert_eq!(read_question(&many).options.len(), MAX_OPTIONS);
    }
}
