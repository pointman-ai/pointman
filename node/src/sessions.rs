//! Resident sessions: agents living in interactive Claude Code sessions the node runs itself, each in a terminal
//! of its own (docs/dev/sessions.md; MB-461, James in #board-eng 7940 [9725]). The
//! node's local socket takes `session.start`, `session.status`, `session.prompt`, `session.stop` and `session.list`,
//! and `session.screen` and `session.keys`, which a person's `pm` on this machine opens a session with, no core in
//! the path (PT-12).
//!
//! - **Where:** one session per agent (James, thread 1018 [5655]), in a terminal its keeper holds (termkeep.rs,
//!   `pointman term-keep --command`, in `sessions/` in the node's state folder). The keeper outlives the node: an
//!   update or a crash leaves the session running, and the node started next takes it up again ([`Sessions::adopt`]).
//!   With no node, a keeper keeps its session for [`ALONE`]; after a reboot the waker resumes what ran (wakes.rs).
//! - **Starting:** the node writes `{argv, env, folder}` to an owner-only launch file, and the keeper's terminal runs
//!   your login shell on one line, `exec pointman-node session-exec <file>`, which reads and deletes the file and
//!   execs `argv` in `folder` with `env` added (`POINTMAN_PANE` among it: the keeper, so its hooks say which pane
//!   they're from). So the session has your environment as an interactive shell has it, the prompt and any token
//!   never sit on a command line, in a history or in a log, and the keeper's program is the agent itself. Of what
//!   Claude Code asks once at start, the node answers only what it asked for itself (loading the board's channel); a
//!   new folder's trust question it never does. A shell that hasn't started its program within
//!   [`STARTS_WITHIN`] (the launch file still unread) is waiting at its startup for what nobody here types, an rc
//!   file's question (oh-my-zsh's "Would you like to update? [Y/n]", MB-801): the session is put away, saying what
//!   its terminal shows, and its run fails so, rather than reading as starting for good.
//! - **Its screen** is the node's own: a vt100 model of its output, which start-up questions, the prompt box, a
//!   model's error and the apps' session terminals read.
//! - **State:** `exited` once its program has ended (the keeper says how: `/exit` ends it with 0), `missing` once its
//!   keeper's gone; otherwise what the session's Claude Code hooks said last (status.rs): working, idle, or blocked
//!   on a permission, a question or a sign-in. One that hasn't reported yet is working (it's starting).
//! - **Prompting:** a bracketed paste and Enter, as Claude Code takes one submission, queued while it works.
//! - **Logs** say the handle, pane and state; never argv, env or a prompt's text.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::json;
use tracing::{info, warn};

use crate::termkeep::{self, FromKeeper};
use crate::types::pointman::node::v1::{
    SocketSessionKeysAnswer, SocketSessionListAnswer, SocketSessionPromptAnswer, SocketSessionScreenAnswer,
    SocketSessionStartAnswer, SocketSessionStartRequest, SocketSessionStatusAnswer, SocketSessionStopAnswer,
    SocketSessionSummary,
};

/// How long a session's keeper keeps it with no node (a shell terminal's keeper, 2 minutes): longer than any
/// update or restart; past it, the waker resumes it when the node's back.
pub const ALONE: Duration = Duration::from_secs(24 * 3600);
/// How long a new session's shell has to start its program (`session-exec` takes the launch file): past it, its
/// startup is waiting for what nobody here types, and the session is put away (MB-801).
pub const STARTS_WITHIN: Duration = Duration::from_secs(60);
/// A session's terminal, in cells.
pub const COLS: u16 = 120;
pub const ROWS: u16 = 40;
/// Lines of scrollback its screen keeps.
const SCROLLBACK: usize = 2000;
/// The keepers' kind for an agent's session (termkeep.rs's `Held`).
const AGENT_KIND: &str = "agent";
const PASTE_START: &str = "\x1b[200~";
const PASTE_END: &str = "\x1b[201~";
/// Bracketed paste on, as a program asks its terminal for it: what an adopted session's screen is given again.
const PASTE_ON: &[u8] = b"\x1b[?2004h";
/// Keys go to a keeper at most this much at once.
const KEYS_AT_ONCE: usize = 32 * 1024;
/// Between named keys, as a person presses them: Claude Code reads one at a time.
const BETWEEN_KEYS: Duration = Duration::from_millis(40);

/// A session as `views` sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub handle: String,
    pub pane: String,
    pub state: State,
    pub since: Option<f64>,
    /// When its state began (unix seconds), as the node first saw it in that state.
    pub state_since: Option<f64>,
    /// Claude Code's session id, as its hooks reported it.
    pub session_id: Option<String>,
    /// Why its program never started, when its shell didn't start it in time: what follows "its shell".
    pub never_started: Option<String>,
}

/// Text to type into a session, without control characters (but newlines and tabs): an escape
/// in it could end the bracketed paste it's typed as and press keys.
pub fn typed_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').collect()
}

/// Why some text isn't typed into a session at all: Claude Code reads a line that starts with `!`
/// as a shell command, `/` as a slash command and `#` as something to remember.
pub fn prompt_refusal(text: &str) -> Option<String> {
    match text.trim_start().chars().next() {
        Some(c @ ('!' | '/' | '#')) => Some(format!(
            "a prompt can't start with {c:?}: Claude Code would read it as a shell command, a slash command or a memory"
        )),
        _ => None,
    }
}

/// A session's state, as the waker sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Working,
    Idle,
    Blocked,
    Exited,
    Missing,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Working => "working",
            State::Idle => "idle",
            State::Blocked => "blocked",
            State::Exited => "exited",
            State::Missing => "missing",
        }
    }
}

/// The board's handles, as the node takes them: `[a-z][a-z0-9_-]{0,31}`.
pub fn valid_handle(h: &str) -> bool {
    let mut chars = h.chars();
    matches!(chars.next(), Some('a'..='z'))
        && h.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// A `session.start` for the agent's session, as the waker asks for it.
pub fn start_request(
    handle: &str,
    folder: &str,
    argv: Vec<String>,
    env: &BTreeMap<String, String>,
    label: &str,
) -> SocketSessionStartRequest {
    SocketSessionStartRequest {
        agent: crate::types::pointman::v1::MemberRef { name: handle.to_string(), ..Default::default() }.into(),
        folder: folder.to_string(),
        argv,
        env: env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        label: Some(label.to_string()),
        ..Default::default()
    }
}

/// A handle the ops take, or why not.
fn check_handle(handle: &str) -> Result<(), String> {
    if valid_handle(handle) {
        return Ok(());
    }
    Err("handle: lowercase letters, digits, '-' and '_', starting with a letter (at most 32)".into())
}

/// A session's label: `@handle`.
pub fn session_label(handle: &str) -> String {
    format!("@{handle}")
}

/// `'...'` for the shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Every process here: its id, its parent's and its process group's.
fn processes() -> Result<Vec<(u32, u32, u32)>, String> {
    if cfg!(target_os = "linux") {
        let mut out = Vec::new();
        for d in std::fs::read_dir("/proc").map_err(|e| format!("/proc: {e}"))?.flatten() {
            let Some(pid) = d.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            // pid (comm) state ppid pgrp …, where comm can hold anything but the last ')'
            let Ok(stat) = std::fs::read_to_string(d.path().join("stat")) else { continue };
            let mut rest = stat.rsplit_once(')').map_or("", |(_, r)| r).split_whitespace().skip(1);
            if let (Some(Ok(ppid)), Some(Ok(pgid))) = (rest.next().map(str::parse), rest.next().map(str::parse)) {
                out.push((pid, ppid, pgid));
            }
        }
        return Ok(out);
    }
    let out = std::process::Command::new("/bin/ps")
        .args(["-A", "-o", "pid=,ppid=,pgid="])
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("ps: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace().map(|x| x.parse::<u32>().ok());
            Some((f.next()??, f.next()??, f.next()??))
        })
        .collect())
}

/// How many commands a program in process group `group` runs: Claude Code starts each Bash call in a process
/// group of its own, under one of its processes (its MCP servers stay in its group). One left running while
/// its session is idle runs in the background.
fn commands_of(group: u32, table: &[(u32, u32, u32)]) -> usize {
    let ours: std::collections::HashSet<u32> = table.iter().filter(|p| p.2 == group).map(|p| p.0).collect();
    table.iter().filter(|p| ours.contains(&p.1) && p.2 != group).count()
}

/// A question Claude Code asks at start, known by its exact words. A session that asks one the node
/// doesn't answer is `blocked`, and says which question it is.
pub struct Question {
    pub name: &'static str,
    /// Its title and question, word for word.
    pub lines: &'static [&'static str],
    /// Its options: the first, and one of the rest.
    pub yes: &'static str,
    pub no: &'static [&'static str],
    /// The node chooses `yes` itself: only for what it asked for on the command line.
    pub answered: bool,
}

/// Claude Code 2.1.284's questions at start, in its own words (from its binary):
/// - **Trust:** "Accessing workspace:", the question, and "Yes, I trust this folder" / "No, exit" (or
///   "No, continue without these permissions"). Its focus starts on "No", and it can say the folder
///   pre-approves tools: never answered by the node.
/// - **The board's channel:** "WARNING: Loading development channels", for the
///   `--dangerously-load-development-channels` the node starts a resident session with, and "I am
///   using this for local development" / "Exit". The node answers it (James, thread 1018 [5638]).
/// - **A folder added:** "Adding a new directory:" and the folder, for an `--add-dir`, and "Yes, add it" /
///   "No, exit" (as nixos showed it, MB-954). The node answers it for a folder its own launch added (a
///   behaviour's files), never another ([`refused`]).
pub const QUESTIONS: &[Question] = &[
    Question {
        name: "trust this folder",
        lines: &["Accessing workspace:", "Quick safety check: Is this a project you created or one you trust?"],
        yes: "Yes, I trust this folder",
        no: &["No, exit", "No, continue without these permissions"],
        answered: false,
    },
    Question {
        name: "loading development channels",
        lines: &["WARNING: Loading development channels"],
        yes: "I am using this for local development",
        no: &["Exit"],
        answered: true,
    },
    Question {
        name: ADDING,
        lines: &["Adding a new directory:", "Is this a directory you created or one you trust?"],
        yes: "Yes, add it",
        no: &["No, exit"],
        answered: true,
    },
];
const ADDING: &str = "adding a directory";

/// The folders a launch adds itself: its `--add-dir=<folder>` arguments (wakes.rs writes one each).
fn added_dirs(argv: &[String]) -> Vec<String> {
    argv.iter().filter_map(|a| a.strip_prefix("--add-dir=")).map(str::to_string).collect()
}

/// Why the node doesn't answer `q` as `screen` asks it, or None when it does: only what it asked for on the
/// command line, so adding a folder only when a row of the screen is one of `added`, whole. A row of its own,
/// not the words around it: when Claude Code draws this dialog again (its terminal's size changing), rows of the
/// first drawing can stay between the second's (its footer under the title), so the folder isn't always right
/// after the title.
fn refused(q: &Question, screen: &str, added: &[String]) -> Option<&'static str> {
    if !q.answered {
        return Some("it isn't the node's to answer");
    }
    let asked = |d: &String| screen.lines().any(|row| row.trim() == d);
    (q.name == ADDING && !added.iter().any(asked)).then_some("no row of it is a folder this launch added")
}

/// How long a starting session that will be asked the question the node answers is watched for it, even once
/// its hooks report (at most the node's settle time), when the question doesn't come.
const STARTUP_LOOK: Duration = Duration::from_secs(8);
/// How long after the node answers a start-up question its hooks' word is the session's own (Claude Code has
/// gone on).
const ANSWERED_SETTLES: Duration = Duration::from_millis(1500);

/// The key that chooses `yes` in a dialog on screen: `enter` when its cursor (`❯`) is on that line,
/// else `up` or `down` toward it. None when the screen shows no cursor or no such line.
pub fn key_toward(screen: &str, yes: &str) -> Option<&'static str> {
    let lines: Vec<&str> = screen.lines().collect();
    // the dialog's own lines: the last "yes" on screen, and the cursor nearest it. A pane a restart reuses still
    // shows the old session's prompt box (`❯ …`) above the dialog, and taking that for the cursor pressed "down"
    // past "yes" and never Enter (thread 10873 [11300]: rtx-render, after a81c03b's idle restart)
    let want = lines.iter().rposition(|l| l.contains(yes))?;
    let at = (0..lines.len()).filter(|&i| lines[i].trim_start().starts_with('❯')).min_by_key(|&i| i.abs_diff(want))?;
    Some(match want.cmp(&at) {
        std::cmp::Ordering::Equal => "enter",
        std::cmp::Ordering::Less => "up",
        std::cmp::Ordering::Greater => "down",
    })
}

/// The question on screen, if it's one of Claude Code's known ones, matched word for word (lines
/// joined, so wrapping doesn't matter).
pub fn startup_question(screen: &str) -> Option<&'static Question> {
    let flat = screen.split_whitespace().collect::<Vec<_>>().join(" ");
    QUESTIONS.iter().find(|q| {
        q.lines.iter().all(|l| flat.contains(l)) && flat.contains(q.yes) && q.no.iter().any(|n| flat.contains(n))
    })
}

/// What `session.start` needs, checked.
struct Launch {
    folder: PathBuf,
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    label: Option<String>,
}

/// Never the prompt or env values, even in a debug print: only how many there are.
impl std::fmt::Debug for Launch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Launch {{ folder: {:?}, argv: [{} args], env: [{} vars] }}",
            self.folder,
            self.argv.len(),
            self.env.len()
        )
    }
}

pub struct Options {
    /// The node's state folder: sessions' keepers in `sessions/`, launch files in `launch/`.
    pub state_dir: PathBuf,
    /// This program: what keepers run (`term-keep`), and sessions start with (`session-exec`).
    pub exe: PathBuf,
    /// The path the node runs from (termkeep.rs's `node_exe`): a keeper talks only to the program there.
    pub node_exe: PathBuf,
    /// The login shell that runs each session's line.
    pub shell: PathBuf,
    /// How long `session.start` waits for the agent to get past starting up.
    pub settle: Duration,
    /// How long a keeper keeps its session with no node: [`ALONE`], shorter in tests.
    pub alone: Duration,
    /// How long a new session's shell has to start its program: [`STARTS_WITHIN`], shorter in tests.
    pub starts_within: Duration,
}

/// One session the node has, through its keeper's socket.
struct Live {
    handle: String,
    /// Its keeper's id: the pane, as the node's ops and its hooks (`POINTMAN_PANE`) name it.
    pane: String,
    since: f64,
    /// Its state as the node last saw it, and when it first saw it so (unix seconds).
    state_at: Mutex<Option<(State, f64)>>,
    keeper: tokio::sync::Mutex<termkeep::Writer>,
    screen: Mutex<vt100::Parser>,
    /// How far into its output (the keeper's count) the screen has taken it.
    seen: AtomicU64,
    /// Why its program ended, once it has, as the keeper said (`the shell exited (0)`).
    exited: Mutex<Option<String>>,
    /// Why its program never started, once the node has put it away for that: what follows "its shell" (`didn't
    /// start its program within 60 s; its terminal shows "…"`).
    never_started: Mutex<Option<String>>,
    /// Its keeper's gone: the socket closed.
    gone: AtomicBool,
    changed: tokio::sync::Notify,
    /// Its program has bracketed paste on, kept beside its keeper (`<pane>.paste`) for the node after this one,
    /// whose screen starts from what the keeper still held: Claude Code turns it on once, at start (PT-12).
    paste: AtomicBool,
    paste_mark: PathBuf,
    /// The folders its launch added ([`added_dirs`]); none for a session a node before this one started.
    added: Mutex<Vec<String>>,
}

impl Live {
    /// `dir`: where its keeper is (the node's `sessions/`).
    fn new(handle: &str, pane: &str, since: f64, keeper: termkeep::Writer, dir: &Path) -> Arc<Live> {
        let paste_mark = dir.join(format!("{pane}.paste"));
        let mut screen = vt100::Parser::new(ROWS, COLS, SCROLLBACK);
        // a session a node before this one saw turn bracketed paste on has it still
        let paste = paste_mark.exists();
        if paste {
            screen.process(PASTE_ON);
        }
        Arc::new(Live {
            handle: handle.to_string(),
            pane: pane.to_string(),
            since,
            state_at: Mutex::new(None),
            keeper: tokio::sync::Mutex::new(keeper),
            screen: Mutex::new(screen),
            seen: AtomicU64::new(0),
            exited: Mutex::new(None),
            never_started: Mutex::new(None),
            gone: AtomicBool::new(false),
            changed: tokio::sync::Notify::new(),
            paste: AtomicBool::new(paste),
            paste_mark,
            added: Mutex::new(Vec::new()),
        })
    }

    /// Whether its program has bracketed paste on now: kept beside its keeper when it changes.
    fn note_paste(&self) {
        let on = self.screen.lock().unwrap().screen().bracketed_paste();
        if self.paste.swap(on, Ordering::SeqCst) != on {
            let kept = if on { std::fs::write(&self.paste_mark, b"") } else { std::fs::remove_file(&self.paste_mark) };
            if let Err(e) = kept {
                warn!("session @{} in {}: keeping its bracketed paste: {e}", self.handle, self.pane);
            }
        }
    }

    /// Its output into the screen, as it comes (acked, so the keeper lets it go), until the keeper's gone.
    async fn read(self: Arc<Live>, mut from: termkeep::Reader) {
        while let Some(m) = from.recv().await {
            match m {
                FromKeeper::Output { at, bytes } => {
                    let end = at + bytes.len() as u64;
                    let seen = self.seen.load(Ordering::SeqCst);
                    if end > seen {
                        // what the screen hasn't had: a keeper sends again what no node acked
                        let skip = seen.saturating_sub(at) as usize;
                        self.screen.lock().unwrap().process(&bytes[skip.min(bytes.len())..]);
                        self.seen.store(end, Ordering::SeqCst);
                        self.note_paste();
                    }
                    let _ = self.keeper.lock().await.ack(end).await;
                    self.changed.notify_waiters();
                }
                FromKeeper::Exited(why) => {
                    info!("session @{} in {}: {why}", self.handle, self.pane);
                    *self.exited.lock().unwrap() = Some(why);
                    let _ = self.keeper.lock().await.ack(self.seen.load(Ordering::SeqCst)).await;
                    self.changed.notify_waiters();
                }
                FromKeeper::Held(_) | FromKeeper::Epoch(_) => {}
            }
        }
        self.gone.store(true, Ordering::SeqCst);
        self.changed.notify_waiters();
    }

    /// Exited once its program has ended, missing once its keeper's gone, else what its hooks said last
    /// (working while it hasn't reported yet: it's starting).
    fn state(&self, status: Option<&crate::status::Status>) -> State {
        if self.exited.lock().unwrap().is_some() {
            return State::Exited;
        }
        if self.gone.load(Ordering::SeqCst) {
            return State::Missing;
        }
        status.and_then(|s| s.state_of_pane(&self.pane)).map_or(State::Working, |(s, _)| s)
    }

    /// Its state, and since when: the first time the node saw it in that state. Core and `pm`'s Chat both say it,
    /// so the two agree (cairn's clean-up, PT-14).
    fn state_since(&self, status: Option<&crate::status::Status>) -> (State, f64) {
        let state = self.state(status);
        let mut at = self.state_at.lock().unwrap();
        match *at {
            Some((s, t)) if s == state => (s, t),
            _ => *at.insert((state, now())),
        }
    }

    /// Whether its program ended on its own, as `/exit` ends Claude Code (exit status 0).
    fn ended_on_purpose(&self) -> bool {
        self.exited.lock().unwrap().as_deref() == Some("the shell exited (0)")
    }

    fn text(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    /// Its screen row by row from the top, with its colours.
    fn ansi(&self) -> String {
        let p = self.screen.lock().unwrap();
        let s = p.screen();
        let (_, cols) = s.size();
        s.rows_formatted(0, cols).map(|r| String::from_utf8_lossy(&r).into_owned()).collect::<Vec<_>>().join("\n")
    }

    async fn keys(&self, bytes: &[u8]) -> Result<(), String> {
        let mut k = self.keeper.lock().await;
        for chunk in bytes.chunks(KEYS_AT_ONCE) {
            k.keys(chunk).await.map_err(|e| format!("@{}'s session's keeper: {e}", self.handle))?;
        }
        Ok(())
    }

    /// Named keys (`enter`, `down`, `ctrl+c`), one at a time, as a person presses them.
    async fn press(&self, keys: &[&str]) -> Result<(), String> {
        for (i, k) in keys.iter().enumerate() {
            let bytes = named_key(k).ok_or_else(|| format!("no key {k:?}"))?;
            if i > 0 {
                tokio::time::sleep(BETWEEN_KEYS).await;
            }
            self.keys(bytes).await?;
        }
        Ok(())
    }

    /// Until its output has been quiet for `quiet`, at most `most`.
    async fn settles(&self, quiet: Duration, most: Duration) {
        let until = Instant::now() + most;
        loop {
            let now = Instant::now();
            if now >= until {
                return;
            }
            let wait = quiet.min(until - now);
            if tokio::time::timeout(wait, self.changed.notified()).await.is_err() {
                return;
            }
        }
    }

    /// The screen drawn again whole: a resize there and back, so its program redraws (a node that adopts it
    /// has only what the keeper still held of its output).
    async fn repaint(&self) {
        let mut k = self.keeper.lock().await;
        let _ = k.resize(COLS, ROWS - 1).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        let _ = k.resize(COLS, ROWS).await;
    }

    async fn hang_up(&self) {
        let _ = self.keeper.lock().await.hangup().await;
    }

    /// Its shell never started its program (its launch file still unread after `within`): why, from the last line
    /// its terminal shows, and its keeper hung up.
    async fn put_away_unstarted(&self, within: Duration) {
        let secs = within.as_secs();
        let why = match last_shown(&self.text()) {
            Some(line) => format!("didn't start its program within {secs} s; its terminal shows {line:?}"),
            None => format!("didn't start its program within {secs} s, and its terminal shows nothing"),
        };
        warn!("session @{} in {}: its shell {why}", self.handle, self.pane);
        *self.never_started.lock().unwrap() = Some(why);
        self.hang_up().await;
    }
}

/// The last line a screen shows, trimmed, at most 160 characters: what a start-up that's stuck waits on.
pub(crate) fn last_shown(screen: &str) -> Option<String> {
    let line = screen.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    Some(line.chars().take(160).collect())
}

/// A new session's pane, its keeper's id: the handle and when it started, in milliseconds written in base 36, so
/// its socket's path fits a Unix socket's 104 bytes (`~/.local/state/message-board/sessions/<32>-<8>.sock`).
fn pane_id(handle: &str, ms: u128) -> String {
    let (mut n, mut digits) = (ms, Vec::new());
    loop {
        digits.push(std::char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    format!("{handle}-{}", digits.iter().rev().collect::<String>())
}

/// What a key's name types (sessions.rs's callers' names).
fn named_key(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "enter" => b"\r",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "escape" => b"\x1b",
        "tab" => b"\t",
        "space" => b" ",
        "backspace" => b"\x7f",
        "ctrl+c" => b"\x03",
        _ => return None,
    })
}

pub struct Sessions {
    opts: Options,
    /// By handle: each agent's one session.
    live: Mutex<HashMap<String, Arc<Live>>>,
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    launches: AtomicU64,
    /// What sessions' hooks say (none in tests that don't give it).
    status: OnceLock<Arc<crate::status::Status>>,
}

type Answer<T> = Result<T, String>;

impl Sessions {
    pub fn new(opts: Options) -> Arc<Self> {
        Arc::new(Sessions {
            opts,
            live: Mutex::default(),
            locks: Mutex::default(),
            launches: AtomicU64::new(0),
            status: OnceLock::new(),
        })
    }

    /// Sessions' hooks, from now on the word on what each is doing.
    pub fn set_status(&self, status: Arc<crate::status::Status>) {
        let _ = self.status.set(status);
    }

    fn status(&self) -> Option<&crate::status::Status> {
        self.status.get().map(|s| s.as_ref())
    }

    /// Where sessions' keepers are.
    fn dir(&self) -> PathBuf {
        self.opts.state_dir.join("sessions")
    }

    /// How many sessions the node has, and how many of those are still going (node health).
    pub fn counts(&self) -> (usize, usize) {
        let live = self.live.lock().unwrap();
        let going = live.values().filter(|l| !matches!(l.state(None), State::Exited | State::Missing)).count();
        (live.len(), going)
    }

    /// What a session's hooks said there is no longer so: it's gone (its records go with it).
    fn forget(&self, pane: &str) {
        if let Some(status) = self.status() {
            status.forget_pane(pane);
        }
        let _ = std::fs::remove_file(self.dir().join(format!("{pane}.paste")));
    }

    fn lock_for(&self, handle: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.locks.lock().unwrap().entry(handle.to_string()).or_default().clone()
    }

    fn of(&self, handle: &str) -> Option<Arc<Live>> {
        self.live.lock().unwrap().get(handle).cloned()
    }

    fn by_pane(&self, pane: &str) -> Option<Arc<Live>> {
        self.live.lock().unwrap().values().find(|l| l.pane == pane).cloned()
    }

    /// The node starts: the sessions a node before it left, from their keepers, which kept them going
    /// meanwhile. One a keeper holds that this node can't talk to (a Mac node signed ad hoc, after an update:
    /// termkeep.rs) is ended, so the waker can resume it here ([`crate::wakes`]).
    pub async fn adopt(&self) {
        let dir = self.dir();
        let mut n = 0;
        for id in termkeep::found(&dir).await {
            match self.adopt_one(&dir, &id).await {
                Ok(handle) => {
                    n += 1;
                    info!("session @{handle} carried on in {id} from the last node");
                }
                Err(why) => {
                    warn!("session keeper {id} not carried on: {why}");
                    self.end_unreachable(&id).await;
                }
            }
        }
        if n > 0 {
            info!("{n} resident session(s) carried on");
        }
    }

    async fn adopt_one(&self, dir: &Path, id: &str) -> Result<String, String> {
        let (mut from, mut to) = termkeep::connect_to_adopt(dir, id).await.map_err(|e| format!("its keeper: {e}"))?;
        let held = match tokio::time::timeout(Duration::from_secs(5), from.recv()).await {
            Ok(Some(FromKeeper::Held(h))) if h.id == id => h,
            _ => {
                let _ = to.hangup().await;
                return Err("its keeper said nothing of it".into());
            }
        };
        let handle = held.handle.clone().filter(|h| held.kind == AGENT_KIND && valid_handle(h));
        let Some(handle) = handle else {
            let _ = to.hangup().await;
            return Err(format!("a {:?} keeper, not an agent's session", held.kind));
        };
        let live = Live::new(&handle, id, held.opened as f64, to, dir);
        tokio::spawn(live.clone().read(from));
        live.repaint().await;
        if let Some(old) = self.live.lock().unwrap().insert(handle.clone(), live) {
            // two keepers for one agent (never made so): the older one goes
            warn!("session @{handle}: {} and {id} both had it; {} is hung up", old.pane, old.pane);
            tokio::spawn(async move { old.hang_up().await });
        }
        Ok(handle)
    }

    /// A keeper this node can't talk to: its program ended (by the pid its hooks gave, checked against Claude
    /// Code's own registry) and the keeper with it, so the conversation is free to be resumed.
    async fn end_unreachable(&self, pane: &str) {
        let Some((pid, session_id)) = self.status().and_then(|s| s.process_in_pane(pane)) else { return };
        let claude_dir = crate::moves::claude_dir();
        let open = crate::runs::off_runtime(|| crate::moves::running(&claude_dir, &session_id));
        if open != Some(i64::from(pid)) {
            return;
        }
        info!("session in {pane} (pid {pid}) is ended: its keeper won't talk to this node");
        // a signal to the session's own program, which Claude Code takes as a request to exit
        let _ = crate::compat::end(pid, false);
    }

    /// `session.list`.
    pub async fn list_sessions(&self) -> Answer<SocketSessionListAnswer> {
        self.list().await
    }

    /// `session.start`: the agent's session, in a terminal of its own.
    pub async fn start_session(&self, req: &SocketSessionStartRequest) -> Answer<SocketSessionStartAnswer> {
        check_handle(&req.agent.name)?;
        let launch = check_launch(req)?;
        self.start(&req.agent.name, launch).await
    }

    /// `session.status`.
    pub fn session_status(&self, handle: &str) -> Answer<SocketSessionStatusAnswer> {
        check_handle(handle)?;
        self.status_of(handle)
    }

    /// `session.prompt`.
    pub async fn prompt_session(&self, handle: &str, text: &str) -> Answer<SocketSessionPromptAnswer> {
        check_handle(handle)?;
        if text.is_empty() {
            return Err("text: what to type".into());
        }
        self.prompt(handle, text).await
    }

    /// `session.stop`.
    pub async fn stop_session(&self, handle: &str) -> Answer<SocketSessionStopAnswer> {
        check_handle(handle)?;
        self.stop(handle).await
    }

    /// `session.screen`: what a pane shows now, with its colours, and its state (PT-12: a person's `pm` draws it).
    pub fn screen_session(&self, pane: &str) -> Answer<SocketSessionScreenAnswer> {
        let live = self.by_pane(pane).ok_or_else(|| format!("no session in {pane}"))?;
        let ((rows, cols), paste) = {
            let p = live.screen.lock().unwrap();
            (p.screen().size(), p.screen().bracketed_paste())
        };
        Ok(SocketSessionScreenAnswer {
            ok: true,
            screen: live.ansi(),
            state: live.state(self.status()).as_str().into(),
            cols: cols.into(),
            rows: rows.into(),
            paste,
            ..Default::default()
        })
    }

    /// `session.keys`: a person's keys into a pane, as they are (PT-12). Only into the agent: once it's gone, the
    /// pane is a shell, and nothing is typed, as the apps' session terminals do (terminals.rs).
    pub async fn keys_session(&self, pane: &str, keys: &str) -> Answer<SocketSessionKeysAnswer> {
        if keys.is_empty() {
            return Err("keys: what to type".into());
        }
        let live = self.by_pane(pane).ok_or_else(|| format!("no session in {pane}"))?;
        if matches!(live.state(self.status()), State::Exited | State::Missing) {
            return Err(format!("@{}'s session has exited", live.handle));
        }
        live.keys(keys.as_bytes()).await?;
        Ok(SocketSessionKeysAnswer { ok: true, state: live.state(self.status()).as_str().into(), ..Default::default() })
    }

    fn status_of(&self, handle: &str) -> Answer<SocketSessionStatusAnswer> {
        Ok(match self.of(handle) {
            Some(l) => SocketSessionStatusAnswer {
                ok: true,
                pane: Some(l.pane.clone()),
                state: l.state(self.status()).as_str().into(),
                ..Default::default()
            },
            None => SocketSessionStatusAnswer { ok: true, state: "missing".into(), ..Default::default() },
        })
    }

    async fn list(&self) -> Answer<SocketSessionListAnswer> {
        let views = self.views().await?;
        crate::members::settle(&views.iter().map(|v| v.handle.as_str()).collect::<Vec<_>>()).await;
        let sessions = views
            .into_iter()
            .map(|v| SocketSessionSummary {
                // (unset for a session no registered agent has: never a reference with half of it)
                agent: crate::members::member(&v.handle).into(),
                pane: v.pane,
                state: v.state.as_str().into(),
                since: v.since,
                state_since: v.state_since,
                ..Default::default()
            })
            .collect();
        Ok(SocketSessionListAnswer { ok: true, sessions, ..Default::default() })
    }

    /// Every session the node has, as it is now, an ended one too until it starts again.
    pub async fn views(&self) -> Result<Vec<View>, String> {
        let mut all: Vec<Arc<Live>> = self.live.lock().unwrap().values().cloned().collect();
        all.sort_by(|a, b| a.handle.cmp(&b.handle));
        Ok(all
            .into_iter()
            .map(|l| {
                let (state, state_since) = l.state_since(self.status());
                View {
                    handle: l.handle.clone(),
                    pane: l.pane.clone(),
                    state,
                    since: Some(l.since),
                    state_since: Some(state_since),
                    // the conversation's id as its hooks reported it
                    session_id: self.status().and_then(|s| s.state_of_pane(&l.pane)).map(|(_, id)| id),
                    never_started: l.never_started.lock().unwrap().clone(),
                }
            })
            .collect())
    }

    /// Whether the agent's session ended on its own (`/exit`), so the node doesn't bring it back at start.
    pub fn ended_on_purpose(&self, handle: &str) -> bool {
        self.of(handle).is_some_and(|l| l.ended_on_purpose())
    }

    /// Why the agent's session never started its program, if the node put it away for that: what follows "its
    /// shell".
    pub fn never_started(&self, handle: &str) -> Option<String> {
        self.of(handle).and_then(|l| l.never_started.lock().unwrap().clone())
    }

    async fn start(&self, handle: &str, launch: Launch) -> Answer<SocketSessionStartAnswer> {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let started = Instant::now();
        // already open: nothing new starts; ended: started again in a new keeper
        if let Some(old) = self.of(handle) {
            let state = old.state(self.status());
            if !matches!(state, State::Exited | State::Missing) {
                info!("session @{handle} is already open in {} ({})", old.pane, state.as_str());
                return Ok(SocketSessionStartAnswer {
                    ok: true,
                    pane: old.pane.clone(),
                    state: state.as_str().into(),
                    existing: Some(true),
                    ..Default::default()
                });
            }
            old.hang_up().await;
            self.forget(&old.pane);
        }
        let pane = pane_id(handle, SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
        let label = launch.label.clone().unwrap_or_else(|| session_label(handle));
        let mut launch = launch;
        launch.env.insert("POINTMAN_PANE".into(), pane.clone());
        let file = self.write_launch(&launch)?;
        let line =
            format!("exec {} session-exec {}", shell_quote(&self.opts.exe.to_string_lossy()), shell_quote(&file));
        let spec = termkeep::Spec {
            dir: self.dir(),
            id: pane.clone(),
            shell: Some(self.opts.shell.clone()),
            command: Some(line),
            folder: launch.folder.clone(),
            cols: COLS,
            rows: ROWS,
            alone: self.opts.alone,
            node_exe: self.opts.node_exe.clone(),
        };
        let live = match self.keeper_for(&spec, handle, &label).await {
            Ok(l) => l,
            Err(e) => {
                let _ = std::fs::remove_file(&file);
                return Err(e);
            }
        };
        // its shell has `starts_within` to start its program (`session-exec` takes the launch file): one still there
        // then was never taken, so the shell's startup is waiting for something (MB-801); it goes, and so does the
        // session, saying what its terminal shows
        let (within, waiting) = (self.opts.starts_within, live.clone());
        tokio::spawn(async move {
            tokio::time::sleep(within).await;
            if std::fs::remove_file(&file).is_ok() {
                waiting.put_away_unstarted(within).await;
            }
        });
        self.live.lock().unwrap().insert(handle.to_string(), live.clone());
        let added = added_dirs(&launch.argv);
        let asks = !added.is_empty() || launch.argv.iter().any(|a| a == crate::wakes::DEV_CHANNELS);
        *live.added.lock().unwrap() = added;
        let (state, question, hooked) = self.settle(handle, &live, asks).await;
        info!(
            "session @{handle} started in {pane}: {}{} ({:.1} s)",
            state.as_str(),
            if hooked { ", as its hooks say" } else { "" },
            started.elapsed().as_secs_f64()
        );
        Ok(SocketSessionStartAnswer {
            ok: true,
            pane,
            state: state.as_str().into(),
            question: question.map(str::to_string),
            hooked: hooked.then_some(true),
            ..Default::default()
        })
    }

    /// A new keeper for the session (its program started in it), told what it holds, its output read from now on.
    #[cfg(unix)]
    async fn keeper_for(&self, spec: &termkeep::Spec, handle: &str, label: &str) -> Result<Arc<Live>, String> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&spec.dir)
            .map_err(|e| format!("{}: {e}", spec.dir.display()))?;
        termkeep::start(&self.opts.exe, spec).await.map_err(|e| format!("@{handle}'s session's keeper: {e}"))?;
        let (mut from, mut to) =
            termkeep::connect(&spec.dir, &spec.id).await.map_err(|e| format!("@{handle}'s session's keeper: {e}"))?;
        let held = termkeep::Held {
            id: spec.id.clone(),
            kind: AGENT_KIND.into(),
            handle: Some(handle.to_string()),
            target: label.to_string(),
            key: String::new(),
            epoch: 0,
            signer: None,
            plain_keys: false,
            keys: true,
            opened: now() as u64,
        };
        let told = async {
            to.setup(&held).await.ok()?;
            match from.recv().await? {
                FromKeeper::Held(h) if h.id == held.id => Some(()),
                _ => None,
            }
        };
        if !matches!(tokio::time::timeout(Duration::from_secs(5), told).await, Ok(Some(()))) {
            let _ = to.hangup().await;
            return Err(format!("@{handle}'s session's keeper didn't take it"));
        }
        let live = Live::new(handle, &spec.id, now(), to, &self.dir());
        tokio::spawn(live.clone().read(from));
        Ok(live)
    }

    /// Windows: a session's keeper holds a PTY, which isn't there yet (MB-358).
    #[cfg(windows)]
    async fn keeper_for(&self, _spec: &termkeep::Spec, handle: &str, _label: &str) -> Result<Arc<Live>, String> {
        Err(format!("@{handle}'s session's keeper: {}", crate::compat::not_yet("terminals")))
    }

    #[cfg(unix)]
    fn write_launch(&self, launch: &Launch) -> Result<String, String> {
        let dir = self.opts.state_dir.join("launch");
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|e| e.to_string())?;
        let n = self.launches.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let path = dir.join(format!("{}-{n}-{nanos}.json", std::process::id()));
        let body = json!({"argv": launch.argv, "env": launch.env, "folder": launch.folder});
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("writing the launch file: {e}"))?;
        f.write_all(body.to_string().as_bytes()).map_err(|e| format!("writing the launch file: {e}"))?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Windows: the launch file is owner-only, which isn't there yet (MB-361).
    #[cfg(windows)]
    fn write_launch(&self, _launch: &Launch) -> Result<String, String> {
        Err(crate::compat::not_yet("writing a session's launch file owner-only").to_string())
    }

    /// Past starting up: answers the questions the node answers, and stops once the session's hooks report
    /// (Claude Code is past its questions at start then, and says what it's doing: `true`), or it's blocked on a
    /// question the node doesn't answer, or its program ended. For a session that will be asked the question the
    /// node answers (`asks`: its launch loads the board's channel), its hooks end it only once that's answered,
    /// or after [`STARTUP_LOOK`] (thread 7940 [9786]: a question nobody answers leaves the session refusing every
    /// prompt). Working once its hooks have said so meanwhile, though its first turn may be over by then (a short
    /// reply): its run is done once it's idle, not after the grace. At the deadline with no word from its hooks,
    /// it's working (still starting).
    async fn settle(&self, handle: &str, live: &Live, asks: bool) -> (State, Option<&'static str>, bool) {
        let began = Instant::now();
        let look = if asks { STARTUP_LOOK.min(self.opts.settle) } else { Duration::ZERO };
        let mut deadline = began + self.opts.settle;
        let mut pressed = 0;
        let mut entered: Option<Instant> = None;
        // when the node last pressed a key: a question of its own is looked at again for `look` from then
        let mut acted = began;
        // the questions it has answered: at most one for each folder its launch added and one for the channel
        let (mut answers, most) = (0, live.added.lock().unwrap().len() + 1);
        let mut worked = false;
        loop {
            if let s @ (State::Exited | State::Missing) = live.state(self.status()) {
                return (s, None, false);
            }
            let screen = live.text();
            if let Some(q) = startup_question(&screen) {
                // one the node asked for (the board's channel): its cursor to "yes", then Enter, a few keys at
                // most, and not again while Claude Code takes the Enter; any other, nothing is pressed: a person
                // answers it, or the session is put away
                let why = refused(q, &screen, &live.added.lock().unwrap());
                let key = key_toward(&screen, q.yes).filter(|_| why.is_none() && pressed < 6);
                match key {
                    Some("enter") | None if entered.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) => {}
                    Some(key) => {
                        pressed += 1;
                        acted = Instant::now();
                        if key == "enter" {
                            // the next question (a launch adds several folders, each asked about) gets its own
                            // few keys and its own time, for as many as the launch can be asked: an Enter that
                            // doesn't take still ends at the deadline
                            entered = Some(acted);
                            answers += 1;
                            if answers <= most {
                                (pressed, deadline) = (0, acted + self.opts.settle);
                            }
                            info!("session @{handle}: answered \"{}\" at start", q.name);
                        } else {
                            // its cursor isn't on "yes": a question not answered yet, so its Enter needn't wait
                            entered = None;
                        }
                        if let Err(e) = live.press(&[key]).await {
                            warn!("session @{handle}: answering \"{}\": {e}", q.name);
                        }
                    }
                    // one of the node's still being drawn (its folder's row, its cursor): looked at again
                    None if q.answered && pressed < 6 && acted.elapsed() < look => {}
                    None => {
                        let rows: Vec<&str> = screen.lines().map(str::trim).filter(|r| !r.is_empty()).collect();
                        warn!(
                            "session @{handle}: Claude Code asks \"{}\" at start; the node doesn't answer it ({}; this launch added {:?}): {:?}",
                            q.name,
                            why.unwrap_or("no cursor on its options"),
                            live.added.lock().unwrap(),
                            rows.join(" | ")
                        );
                        return (State::Blocked, Some(q.name), false);
                    }
                }
                if Instant::now() > deadline {
                    return (State::Blocked, Some(q.name), false);
                }
                live.settles(Duration::from_millis(200), Duration::from_millis(200)).await;
                continue;
            }
            if let Some((hooked, _)) = self.status().and_then(|s| s.state_of_pane(&live.pane)) {
                worked |= hooked == State::Working;
                let answered = entered.is_some_and(|t| t.elapsed() >= ANSWERED_SETTLES);
                if answered || began.elapsed() >= look {
                    return (if worked && hooked == State::Idle { State::Working } else { hooked }, None, true);
                }
            }
            if Instant::now() > deadline {
                return (State::Working, None, false);
            }
            live.settles(Duration::from_millis(200), Duration::from_millis(200)).await;
        }
    }

    /// A session blocked on a start-up question the node answers (one `settle` missed): answered now, as
    /// `settle` would have, within a few seconds. Whether it's past it.
    async fn answer_startup(&self, handle: &str, live: &Live) -> bool {
        let until = Instant::now() + Duration::from_secs(6);
        let mut entered: Option<Instant> = None;
        loop {
            let screen = live.text();
            let Some(q) = startup_question(&screen) else { return entered.is_some() };
            if refused(q, &screen, &live.added.lock().unwrap()).is_some() || Instant::now() > until {
                return false;
            }
            if !entered.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                if let Some(key) = key_toward(&screen, q.yes) {
                    if key == "enter" {
                        entered = Some(Instant::now());
                        warn!("session @{handle}: was still asked \"{}\" at start; answered it now", q.name);
                    }
                    if let Err(e) = live.press(&[key]).await {
                        warn!("session @{handle}: answering \"{}\": {e}", q.name);
                        return false;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn prompt(&self, handle: &str, text: &str) -> Answer<SocketSessionPromptAnswer> {
        let text = &typed_text(text);
        if text.trim().is_empty() {
            return Err("text: what to type".into());
        }
        if let Some(why) = prompt_refusal(text) {
            return Err(why);
        }
        // with start and stop held off: the session can't change under it
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let live = self.of(handle).ok_or_else(|| format!("no session for @{handle}"))?;
        match live.state(self.status()) {
            State::Exited | State::Missing => return Err(format!("@{handle}'s session has exited")),
            // a question at start the node answers is answered now; anything else it asks, a person does
            State::Blocked if !self.answer_startup(handle, &live).await => {
                return Err(format!("@{handle}'s session is asking a question (blocked)"));
            }
            _ => {}
        }
        submit(&live, text).await?;
        // the state once it's taken: working (or still idle if it hasn't started yet)
        let deadline = Instant::now() + Duration::from_secs(3);
        let state = loop {
            let s = live.state(self.status());
            if s != State::Idle || Instant::now() > deadline {
                break s;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        info!("prompt for @{handle} ({} characters) into {}: {}", text.chars().count(), live.pane, state.as_str());
        Ok(SocketSessionPromptAnswer { ok: true, state: state.as_str().into(), ..Default::default() })
    }

    // ------------------------------------------------------------ for terminals, questions and moves

    /// The pane the agent's open session runs in, if there is one.
    pub async fn pane_of(&self, handle: &str) -> Result<Option<String>, String> {
        Ok(self.of(handle).filter(|l| !matches!(l.state(None), State::Exited | State::Missing)).map(|l| l.pane.clone()))
    }

    /// What a pane shows now, row by row from the top: plain text, or with its colours (`ansi`).
    pub async fn screen(&self, pane: &str, ansi: bool) -> Result<String, String> {
        let live = self.by_pane(pane).ok_or_else(|| format!("no session in {pane}"))?;
        Ok(if ansi { live.ansi() } else { live.text() })
    }

    /// A pane's state now (`missing` once it's gone).
    pub async fn pane_state(&self, pane: &str) -> State {
        self.by_pane(pane).map_or(State::Missing, |l| l.state(self.status()))
    }

    /// Bytes as a person's keyboard sends them, into a pane: control keys and escapes included.
    pub async fn send_raw(&self, pane: &str, text: &str) -> Result<(), String> {
        let live = self.by_pane(pane).ok_or_else(|| format!("no session in {pane}"))?;
        live.keys(text.as_bytes()).await
    }

    /// Named keys into a pane (`down`, `enter`).
    pub async fn send_keys(&self, pane: &str, keys: &[&str]) -> Result<(), String> {
        let live = self.by_pane(pane).ok_or_else(|| format!("no session in {pane}"))?;
        live.press(keys).await
    }

    /// A pane's size in cells (columns, rows).
    pub async fn pane_size(&self, pane: &str) -> Option<(u16, u16)> {
        let live = self.by_pane(pane)?;
        let (rows, cols) = live.screen.lock().unwrap().screen().size();
        Some((cols, rows))
    }

    async fn stop(&self, handle: &str) -> Answer<SocketSessionStopAnswer> {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let Some(live) = self.live.lock().unwrap().remove(handle) else {
            return Ok(SocketSessionStopAnswer { ok: true, ..Default::default() });
        };
        let exited = self.put_away(&live).await;
        self.forget(&live.pane);
        info!("session @{handle} stopped ({}{})", live.pane, if exited { "" } else { "; hung up with its keeper" });
        Ok(SocketSessionStopAnswer { ok: true, stopped: Some(true), ..Default::default() })
    }

    /// How many commands the program in the pane runs ([`commands_of`]): while its session is idle, those it
    /// left running in the background, which ending it would end. Its program leads its own process group (its
    /// keeper's terminal's), by the pid its hooks gave.
    pub async fn commands(&self, pane: &str) -> Result<usize, String> {
        let live = self.by_pane(pane).ok_or_else(|| format!("no session in {pane}"))?;
        if matches!(live.state(None), State::Exited | State::Missing) {
            return Ok(0);
        }
        let Some((pid, _)) = self.status().and_then(|s| s.process_in_pane(pane)) else {
            return Err("its hooks haven't said its process".into());
        };
        Ok(commands_of(pid, &tokio::task::spawn_blocking(processes).await.map_err(|e| e.to_string())??))
    }

    /// Ends the agent's program, so it can start again (a restart, wakes.rs): `/exit` (a paste, so Claude Code's
    /// vim mode doesn't matter) and Enter, then its program gone within `wait`. Its pane. Nothing is sent to one
    /// that has ended already.
    pub async fn end(&self, handle: &str, wait: Duration) -> Result<String, String> {
        let lock = self.lock_for(handle);
        let _guard = lock.lock().await;
        let live = self.of(handle).ok_or_else(|| format!("no session for @{handle}"))?;
        if matches!(live.state(self.status()), State::Exited | State::Missing) {
            return Ok(live.pane.clone());
        }
        submit(&live, "/exit").await?;
        let until = Instant::now() + wait;
        while !matches!(live.state(None), State::Exited | State::Missing) {
            if Instant::now() >= until {
                return Err(format!("@{handle}'s session was sent /exit but still runs in {}", live.pane));
            }
            live.settles(Duration::from_millis(250), Duration::from_millis(250)).await;
        }
        info!("session @{handle} ended in {}", live.pane);
        Ok(live.pane.clone())
    }

    /// Ends a session and its keeper. Ctrl-C ends a turn, then Claude Code itself ("Press Ctrl-C again to exit");
    /// the conversation is saved as it goes, so it stays resumable. True when its program exited before its
    /// keeper hung it up.
    async fn put_away(&self, live: &Live) -> bool {
        let mut exited = false;
        for _ in 0..3 {
            if matches!(live.state(None), State::Exited | State::Missing) {
                exited = true;
                break;
            }
            let _ = live.press(&["ctrl+c"]).await;
            let until = Instant::now() + Duration::from_millis(700);
            while Instant::now() < until {
                live.settles(Duration::from_millis(100), Duration::from_millis(100)).await;
                if matches!(live.state(None), State::Exited | State::Missing) {
                    exited = true;
                    break;
                }
            }
            if exited {
                break;
            }
        }
        live.hang_up().await;
        exited
    }
}

/// Text typed as Claude Code takes one submission: a bracketed paste, a moment for it to take the paste, then
/// Enter.
async fn submit(live: &Live, text: &str) -> Result<(), String> {
    live.keys(format!("{PASTE_START}{text}{PASTE_END}").as_bytes()).await?;
    live.settles(Duration::from_millis(150), Duration::from_secs(1)).await;
    live.keys(b"\r").await
}

fn check_launch(req: &SocketSessionStartRequest) -> Result<Launch, String> {
    let folder = PathBuf::from(&req.folder);
    if !folder.is_absolute() || !folder.is_dir() {
        return Err("folder: an absolute path to a folder that exists".into());
    }
    let argv = req.argv.clone();
    if argv.is_empty() || argv[0].is_empty() {
        return Err("argv: the command to run, as a list".into());
    }
    let env: BTreeMap<String, String> = req.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for k in env.keys() {
        let ok = k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ok {
            return Err("env: names of letters, digits and '_'".into());
        }
    }
    let label = req.label.as_ref().filter(|l| !l.trim().is_empty()).map(|l| l.chars().take(120).collect());
    Ok(Launch { folder, argv, env, label })
}

/// `pointman-node session-exec <file>`: in the session's terminal, reads and deletes the launch file and
/// becomes `argv` (in `folder`, with `env` added). Only returns if that fails.
#[cfg(unix)]
pub fn exec_launch(file: &Path) -> i32 {
    use std::os::unix::process::CommandExt;
    // taken first, by a rename, so the node's check that the program started (it removes a launch file still there
    // past `starts_within`) and this read can't both have it
    let taken = file.with_extension("taken");
    let text = std::fs::rename(file, &taken).and_then(|_| std::fs::read_to_string(&taken));
    let _ = std::fs::remove_file(&taken);
    let Ok(text) = text else {
        eprintln!("pointman-node: this session's launch is gone (already used, or expired)");
        return 1;
    };
    #[derive(Deserialize)]
    struct L {
        argv: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        folder: PathBuf,
    }
    let Ok(l) = serde_json::from_str::<L>(&text) else {
        eprintln!("pointman-node: a launch file that isn't one");
        return 1;
    };
    let Some((program, args)) = l.argv.split_first() else {
        eprintln!("pointman-node: nothing to run");
        return 1;
    };
    // an agent's plain `pm` prints help, even in this terminal (cli/view.rs)
    let (view, off) = crate::cli::view::OFF;
    let err = std::process::Command::new(program).args(args).envs(&l.env).env(view, off).current_dir(&l.folder).exec();
    // exec() puts SIGPIPE back to the default for the program it starts, before it starts it, and leaves it there
    // when the exec fails: put Rust's SIG_IGN back, or this process (the unit tests' one too) dies at its next
    // write to a closed pipe (MB-571: the unit tests killed by SIGPIPE about one run in three, nixos)
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    eprintln!("pointman-node: couldn't start {program}: {err}");
    127
}

/// Windows: sessions run in the node's terminals, which aren't there yet (MB-358).
#[cfg(windows)]
pub fn exec_launch(file: &Path) -> i32 {
    let _ = std::fs::remove_file(file);
    eprintln!("pointman-node: {}", crate::compat::not_yet("a session's launch"));
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_programs_commands_are_its_childrens_own_process_groups() {
        // claude 100 (its group), its MCP servers 101 and 102 in it, a Bash call 103 in its own group, and that
        // call's child 104 in that one; elsewhere, a shell 200 and its job 201
        let table = [
            (100, 50, 100),
            (101, 100, 100),
            (102, 100, 100),
            (103, 100, 103),
            (104, 103, 103),
            (200, 1, 200),
            (201, 200, 201),
        ];
        assert_eq!(commands_of(100, &table), 1);
        assert_eq!(commands_of(100, &table[..3]), 0, "its MCP servers aren't commands");
        assert_eq!(commands_of(100, &[(100, 50, 100), (103, 100, 103), (105, 100, 105)]), 2);
        // this test's own process is in the table, under its parent
        let me = std::process::id();
        let all = processes().unwrap();
        assert!(all.iter().any(|p| p.0 == me && p.1 == std::os::unix::process::parent_id()), "{}", all.len());
    }

    #[test]
    fn handles_labels_and_names() {
        assert!(valid_handle("scene") && valid_handle("a") && valid_handle("ab_c-9"));
        assert!(!valid_handle("Scene") && !valid_handle("9a") && !valid_handle("") && !valid_handle("a b"));
        assert!(!valid_handle(&"a".repeat(33)) && valid_handle(&"a".repeat(32)));
        assert_eq!(session_label("scene"), "@scene");
    }

    #[test]
    fn a_panes_socket_fits() {
        assert_eq!(pane_id("scout", 0), "scout-0");
        assert_eq!(pane_id("scout", 1_760_400_932_118), "scout-mgpt9gk6");
        let longest = format!(
            "/Users/alexjohnson/.local/state/message-board/sessions/{}.sock",
            pane_id(&"a".repeat(32), u64::MAX as u128 / 1000)
        );
        assert!(longest.len() <= 104, "{} bytes", longest.len());
    }

    #[test]
    fn named_keys_are_what_a_keyboard_sends() {
        assert_eq!(named_key("enter"), Some(&b"\r"[..]));
        assert_eq!(named_key("down"), Some(&b"\x1b[B"[..]));
        assert_eq!(named_key("ctrl+c"), Some(&b"\x03"[..]));
        assert_eq!(named_key("Enter"), None);
    }

    #[test]
    fn some_prompts_are_never_typed() {
        for bad in ["!rm -rf ~", "/exit", "#remember this", "  !ls", "\n/clear"] {
            assert!(prompt_refusal(bad).is_some(), "{bad:?}");
        }
        for ok in ["New on the Message Board for you: [7]", "a / b", "fix #12", "say hi!"] {
            assert!(prompt_refusal(ok).is_none(), "{ok:?}");
        }
    }

    #[test]
    fn typed_text_has_no_escapes() {
        assert_eq!(typed_text("hi\x1b[201~\x1b:q!\r\nthere\tx\u{7f}"), "hi[201~:q!\nthere\tx");
        assert_eq!(typed_text("New on the Message Board for you: [7]"), "New on the Message Board for you: [7]");
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/a b/c"), "'/a b/c'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn questions_at_start() {
        // Claude Code 2.1.284's trust dialog, as it renders (wrapped), word for word
        let trust = "Accessing workspace:\n\n /private/tmp/x\n\n Quick safety check: Is this a project you created or one\n you trust? (Like your own code, a well-known open source project, or work from your team).\n If not, take a moment to review what's in this folder first.\n\n Claude Code'll be able to read, edit, and execute files here.\n\n Security guide\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel";
        assert_eq!(startup_question(trust).map(|q| q.name), Some("trust this folder"));
        let gated = trust.replace("No, exit", "No, continue without these permissions");
        assert!(startup_question(&gated).is_some());
        // loose words, an older wording, or the question without its options: not it
        let older = "Do you trust the files in this folder?\n\n /tmp/x\n\n❯ 1. Yes, proceed\n  2. No, exit\n\n Enter to confirm · Esc to exit";
        assert!(startup_question(older).is_none());
        assert!(startup_question("trust this folder? enter to confirm").is_none());
        assert!(startup_question(&trust.replace("Yes, I trust this folder", "Yes")).is_none());
        assert!(startup_question("❯ reply with the word ok\n⏺ ok\n  -- INSERT -- ⏵⏵ auto mode on").is_none());
        // the node never answers it: nothing to press
        assert!(!startup_question(trust).unwrap().answered);
    }

    #[test]
    fn adding_a_folder_is_answered_only_for_the_launchs_own() {
        // Claude Code 2.1.330's dialog for --add-dir at start, byte for byte as nixos's terminal got it (MB-954:
        // `script`'s captures, its own first and last line off), on a screen as the node keeps one
        let dir = "/home/alexjohnson/.local/share/message-board/extensions/cve/0.14.2";
        let added = added_dirs(&["claude".into(), format!("--add-dir={dir}"), "--resume".into()]);
        assert_eq!(added, [dir]);
        // at the node's own size (COLS x ROWS), drawn once: the folder under the title, the cursor on "No, exit"
        let bytes = include_bytes!("../tests/fixtures/add_dir_dialog_120.bin");
        let shown = |bytes: &[u8]| {
            let mut screen = vt100::Parser::new(ROWS, COLS, 0);
            screen.process(bytes);
            screen.screen().contents()
        };
        let dialog = shown(bytes);
        let q = startup_question(&dialog).expect("the dialog");
        assert_eq!((q.name, key_toward(&dialog, q.yes), refused(q, &dialog, &added)), (ADDING, Some("down"), None));
        // its cursor comes in a later write, after Claude Code has asked its terminal about itself: the first
        // frame is the whole question with no key to press yet, which the node took for one it couldn't answer
        let asks = bytes.windows(6).position(|w| w == b"\x1b]11;?").unwrap();
        let first = shown(&bytes[..asks]);
        assert_eq!(startup_question(&first).map(|q| (q.name, refused(q, &first, &added))), Some((ADDING, None)));
        assert_eq!(key_toward(&first, q.yes), None);
        // at 160 x 50 after a resize, drawn twice: the first drawing's footer is left between the second's title
        // and its folder
        let mut screen = vt100::Parser::new(50, 160, 0);
        screen.process(include_bytes!("../tests/fixtures/add_dir_dialog.bin"));
        let dialog = screen.screen().contents();
        let rows: Vec<&str> = dialog.lines().map(str::trim).filter(|r| !r.is_empty()).collect();
        let title = rows.iter().rposition(|r| *r == "Adding a new directory:").unwrap();
        assert_eq!(rows[title + 1..title + 3], ["Enter to confirm \u{b7} Esc to cancel", dir]);
        let q = startup_question(&dialog).expect("the dialog");
        assert_eq!((q.name, key_toward(&dialog, q.yes), refused(q, &dialog, &added)), (ADDING, Some("down"), None));
        // a folder the launch didn't add, or one that only starts or ends like it: a person's to answer
        assert!(refused(q, &dialog, &[]).is_some());
        assert!(refused(q, &dialog, &[dir.replace("0.14.2", "0.14")]).is_some());
        assert!(refused(q, &dialog, &[dir.replace("/home", "/x/home"), format!("{dir}/skills")]).is_some());
        // the channel's question never depends on the folders, and trusting the launch folder is never the node's
        assert!(refused(&QUESTIONS[1], "", &[]).is_none() && refused(&QUESTIONS[0], &dialog, &added).is_some());
    }

    #[test]
    fn the_dev_channels_question_is_answered() {
        // Claude Code 2.1.284's dialog for --dangerously-load-development-channels, in its own words
        let dialog = |cursor_on_yes: bool| {
            let (yes, exit) = if cursor_on_yes { ("❯", " ") } else { (" ", "❯") };
            format!(
                " WARNING: Loading development channels\n\n --dangerously-load-development-channels is for local channel development only. Do not use this option to run channels you have downloaded off the internet.\n\n Please use --channels to run a list of approved channels.\n\n Channels: server:pointman-agent-channel\n\n {yes} 1. I am using this for local development\n {exit} 2. Exit\n\n Enter to confirm · Esc to cancel"
            )
        };
        let q = startup_question(&dialog(true)).expect("the dialog");
        assert_eq!((q.name, q.answered), ("loading development channels", true));
        // Enter only with the cursor on "I am using this for local development"; else toward it
        assert_eq!(key_toward(&dialog(true), q.yes), Some("enter"));
        assert_eq!(key_toward(&dialog(false), q.yes), Some("up"));
        let below = "❯ 1. Exit\n  2. I am using this for local development";
        assert_eq!(key_toward(below, q.yes), Some("down"));
        // no cursor, or no such line: nothing is pressed
        assert_eq!(key_toward(&dialog(true).replace('❯', " "), q.yes), None);
        assert_eq!(key_toward("❯ 1. Exit", q.yes), None);
        // a pane a restart reused: the old session's prompt box above the dialog isn't its cursor
        let reused = format!("❯ /exit\n  ⎿  Bye!\n$ claude …\n{}", dialog(true));
        assert_eq!(key_toward(&reused, q.yes), Some("enter"));
        let reused = format!("❯ /exit\n  ⎿  Bye!\n$ claude …\n{}", dialog(false));
        assert_eq!(key_toward(&reused, q.yes), Some("up"));
        // the words without the warning aren't it
        assert!(startup_question("I am using this for local development\nExit").is_none());
    }

    #[test]
    fn launches_are_checked() {
        let dir = std::env::temp_dir();
        let folder = dir.to_string_lossy().into_owned();
        let ok = SocketSessionStartRequest {
            folder: folder.clone(),
            argv: vec!["claude".into(), "hi".into()],
            env: [("MB_RUN_ID".to_string(), "5".to_string())].into_iter().collect(),
            ..Default::default()
        };
        assert!(check_launch(&ok).is_ok());
        let relative = SocketSessionStartRequest { folder: "x".into(), argv: vec!["a".into()], ..Default::default() };
        assert!(check_launch(&relative).unwrap_err().starts_with("folder"));
        let empty = SocketSessionStartRequest { folder: folder.clone(), ..Default::default() };
        assert!(check_launch(&empty).unwrap_err().starts_with("argv"));
        let bad_env = SocketSessionStartRequest {
            folder,
            argv: vec!["a".into()],
            env: [("A=B".to_string(), "x".to_string())].into_iter().collect(),
            ..Default::default()
        };
        assert!(check_launch(&bad_env).unwrap_err().starts_with("env"));
    }

    #[test]
    fn a_stuck_start_says_the_last_line_it_shows() {
        let screen = "Last login: Mon Nov  2\n[oh-my-zsh] Would you like to update? [Y/n]   \n\n\n";
        assert_eq!(last_shown(screen).as_deref(), Some("[oh-my-zsh] Would you like to update? [Y/n]"));
        assert_eq!(last_shown("\n  \n"), None);
        assert_eq!(last_shown(&"x".repeat(500)).map(|l| l.len()), Some(160));
    }

    #[cfg(unix)]
    #[test]
    fn exec_launch_reads_and_removes_its_file() {
        let dir = std::env::temp_dir().join(format!("pointman-node-exec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("l.json");
        // a program that doesn't exist: exec fails, and the file is gone either way
        std::fs::write(&file, json!({"argv": ["/nonexistent/x"], "env": {}, "folder": dir}).to_string()).unwrap();
        assert_eq!(exec_launch(&file), 127);
        // the failed exec left SIGPIPE ignored, as Rust had it (MB-571), not at the default for every test here
        let mut now: libc::sigaction = unsafe { std::mem::zeroed() };
        unsafe { libc::sigaction(libc::SIGPIPE, std::ptr::null(), &mut now) };
        assert_eq!(now.sa_sigaction, libc::SIG_IGN, "SIGPIPE isn't ignored after a failed exec");
        assert!(!file.exists());
        assert!(!file.with_extension("taken").exists());
        assert_eq!(exec_launch(&file), 1);
        std::fs::remove_dir_all(dir).ok();
    }
}
