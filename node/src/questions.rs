//! Agents' questions as cards (MB-259): when herdr says a resident session is `blocked`, the node
//! reads the question on its screen and sends it to core (`POST /v1/node/questions`), which posts
//! it in the session's thread with a button per option. A tap comes back as `session.answer`, and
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
//!   dialog, and core can't type anything else this way.
//! - The trust question Claude Code asks at start isn't sent: the waker deals with it.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, value::to_raw_value, Map, Value};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use crate::jobs::{self, Outcome};
use crate::proto::Command;
use crate::sessions::{self, Sessions, State};
use crate::stream::Stream;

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
}

impl Asked {
    /// The same question (whichever option is chosen on screen).
    pub fn same(&self, other: &Asked) -> bool {
        self.kind == other.kind && self.text == other.text && self.options == other.options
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
    let lines: Vec<&str> = screen.lines().map(unboxed).collect();
    // no menu: the screen's last lines, as text
    let text_alone = || {
        let shown: Vec<&str> = lines.iter().rev().filter(|l| !l.trim().is_empty()).take(15).copied().collect();
        let shown: Vec<&str> = shown.into_iter().rev().collect();
        Asked { kind: "question", text: as_text(&shown), options: vec![], focus: None }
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
        options.push(Choice { key: (n + 1).to_string(), label: cut(label.trim(), MAX_LABEL) });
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
    Asked { kind, text, options, focus }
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
    /// When sending last failed: tried again after a while.
    failed_at: Option<Instant>,
    retry_after: Duration,
}

pub struct Questions {
    stream: Arc<Stream>,
    sessions: Arc<Sessions>,
    poll: Duration,
    sent: Mutex<HashMap<(String, u64), Sent>>,
    serial: AtomicU64,
}

impl Questions {
    pub fn new(stream: Arc<Stream>, sessions: Arc<Sessions>, poll: Duration) -> Arc<Self> {
        Arc::new(Questions { stream, sessions, poll, sent: Mutex::default(), serial: AtomicU64::new(0) })
    }

    /// Looks at the resident sessions while the node takes `session.answer`.
    pub async fn watch(self: Arc<Self>) {
        // a question read once, waiting to read the same again
        let mut seen: HashMap<(String, u64), (String, Asked)> = HashMap::new();
        loop {
            tokio::time::sleep(self.poll).await;
            if !self.stream.takes("session.answer") {
                continue;
            }
            let views = match self.sessions.views().await {
                Ok(v) => v,
                Err(e) => {
                    debug!("questions: {e}");
                    continue;
                }
            };
            let mut blocked: HashMap<(String, u64), (String, Asked)> = HashMap::new();
            for v in views.iter().filter(|v| v.state == State::Blocked) {
                let Ok(screen) = self.sessions.screen(&v.pane, false).await else { continue };
                if sessions::startup_question(&screen).is_some() {
                    continue;
                }
                let asked = read_question(&screen);
                if asked.options.is_empty() {
                    debug!("@{} #{} is blocked with no menu on screen: nothing to send", v.handle, v.thread);
                    continue;
                }
                blocked.insert((v.handle.clone(), v.thread), (v.pane.clone(), asked));
            }
            // what's no longer asked is gone
            let ended: Vec<(String, u64)> = {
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
    fn send(self: &Arc<Self>, key: &(String, u64), pane: &str, asked: Asked, retry: bool) {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        {
            let mut sent = self.sent.lock().unwrap();
            if retry {
                if let Some(s) = sent.get_mut(key) {
                    s.sending = true;
                    s.serial = serial;
                }
            } else {
                sent.insert(
                    key.clone(),
                    Sent {
                        serial,
                        pane: pane.to_string(),
                        asked: asked.clone(),
                        id: None,
                        sending: true,
                        answered: false,
                        failed_at: None,
                        retry_after: Duration::from_secs(30),
                    },
                );
            }
        }
        let (handle, thread) = key.clone();
        let options: Vec<Value> = asked.options.iter().map(|c| json!({"key": c.key, "label": c.label})).collect();
        let body = json!({"handle": handle, "thread": thread, "pane": pane, "kind": asked.kind, "text": asked.text,
                          "options": options});
        let me = self.clone();
        let key = key.clone();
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
                match sent.get_mut(&key) {
                    Some(s) if s.serial == serial => {
                        s.sending = false;
                        match &id {
                            Some(id) => {
                                s.id = Some(id.clone());
                                s.failed_at = None;
                                info!("@{} #{} is asking ({}): card {id}", key.0, key.1, s.asked.kind);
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
                                    warn!("sending @{}'s question in #{} to core: {status}", key.0, key.1);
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
    fn end(&self, key: &(String, u64)) {
        let Some(s) = self.sent.lock().unwrap().remove(key) else { return };
        match (&s.id, s.answered) {
            (Some(id), false) => {
                info!("@{} #{} isn't asking any more: card {id} gone", key.0, key.1);
                self.gone(id);
            }
            _ => debug!("@{} #{}: question over", key.0, key.1),
        }
    }

    fn gone(&self, id: &str) {
        let stream = self.stream.clone();
        let path = format!("/v1/node/questions/{id}");
        tokio::spawn(async move { jobs::patch(&stream, &path, &json!({"state": "gone"}), &path).await });
    }

    /// One `session.answer`: the option chosen on screen, or failed with why (core opens the card again).
    pub async fn answer(&self, cmd: &Command) -> Outcome {
        match self.choose(&cmd.params).await {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(result) },
            Err(why) => {
                warn!("session.answer not typed: {why}");
                Outcome { status: "failed", message: why, result: None }
            }
        }
    }

    async fn choose(&self, p: &Value) -> Result<(String, Value), String> {
        let id = p.get("question").and_then(Value::as_str).ok_or("no question")?;
        let handle = p.get("handle").and_then(Value::as_str).unwrap_or_default().to_string();
        let thread = p.get("thread").and_then(Value::as_u64).ok_or("no thread")?;
        let key = p.get("key").and_then(Value::as_str).ok_or("no key")?;
        let k = (handle.clone(), thread);
        let (pane, asked) = {
            let sent = self.sent.lock().unwrap();
            let s = sent
                .get(&k)
                .filter(|s| s.id.as_deref() == Some(id))
                .ok_or_else(|| format!("question {id} isn't open on this node (@{handle} #{thread})"))?;
            if s.answered {
                return Err(format!("question {id} was answered already"));
            }
            (s.pane.clone(), s.asked.clone())
        };
        if let Some(given) = p.get("pane").and_then(Value::as_str) {
            if given != pane {
                return Err(format!("question {id} is in pane {pane}, not {given}"));
            }
        }
        if !asked.options.iter().any(|c| c.key == key) {
            return Err(format!("{key:?} isn't one of question {id}'s options"));
        }
        // right before the keys go in: still asking, the same question
        if self.sessions.pane_state(&pane).await != State::Blocked {
            return Err(format!("@{handle} isn't asking any more"));
        }
        let now = read_question(&self.sessions.screen(&pane, false).await?);
        if !now.same(&asked) {
            return Err("the question on screen changed: nothing was typed".into());
        }
        let keys = now.keys_for(key).ok_or("which option is chosen on screen isn't clear: nothing was typed")?;
        self.sessions.send_keys(&pane, &keys).await?;
        let label = asked.options.iter().find(|c| c.key == key).map(|c| c.label.clone()).unwrap_or_default();
        if let Some(s) = self.sent.lock().unwrap().get_mut(&k) {
            s.answered = true;
        }
        info!("question {id}: option {key} chosen for @{handle} #{thread} (pane {pane})");
        Ok((
            format!("chose \"{}\" for @{handle}", cut(&label, 80)),
            json!({"question": id, "key": key, "label": label}),
        ))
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
    fn long_text_and_labels_are_cut() {
        let long = format!("{}\n❯ 1. {}\n  2. no", "x".repeat(5000), "y".repeat(500));
        let a = read_question(&long);
        assert_eq!(a.text.chars().count(), MAX_TEXT);
        assert_eq!(a.options[0].label.chars().count(), MAX_LABEL);
        let many: String = (1..=12).map(|n| format!("{} {n}. o{n}\n", if n == 1 { "❯" } else { " " })).collect();
        assert_eq!(read_question(&many).options.len(), MAX_OPTIONS);
    }
}
