//! The view plain `pm` opens on a terminal (PT-4, epic PT-1; James, thread 2800 [16800]: "a gods eye view
//! of my pointman network and activity"), as its page shapes it:
//! https://spacesheep.dev/@james/mb-545-your-whole-pointman-live-in-one-terminal
//!
//! This is its frame: eight screens, Tab and Shift+Tab between them (James, [16848]: digits stay free to answer
//! decisions), and what this machine's node may read today: the network's machines, their extensions, their
//! agents' sessions and memory (GET …/nodes). Runs, Needs you, projects and activity come once core lets a node
//! read what an agent reads (PT-3, PT-6; James, [16875]).
//!
//! Chat (PT-12; James, thread 4555 [25669], [25677]) is for when the board can't be reached: this machine's agents'
//! sessions, from the node's own socket, and Enter opens one live, its terminal drawn here and your keys typed into
//! it, with no core in the path. Anyone with the view open may (James, [25674]: "TUI is a last resort and should
//! be permissive").
//!
//! Agents and Chat list every agent in the registry, not only those with a session (PT-13): most are woken on a
//! mention for a run that ends with its turn, so a node's sessions are only its resident agents'. Despawned ones are
//! left out, and those not active in a week fold into one line till `a` shows them (shipwright's review, [28142]).

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap};
use ratatui::Frame;
use serde_json::{json, Value};

use super::admin::{epoch, hhmm, local_hhmm};
use super::api;

/// Set in every agent's session and run (sessions.rs, runs.rs): an agent's plain `pm` prints help, even in a
/// terminal of its own, as some clients' shell tools are (cairn, thread 2800 [16840]).
pub const OFF: (&str, &str) = ("POINTMAN_VIEW", "off");

/// Free disk under this shows red: builds and renders start failing (thread 1018, 19 Oct).
const LOW_DISK_GB: f64 = 20.0;

/// How often the machines are asked for again.
const EVERY: Duration = Duration::from_secs(5);

/// How often the registry's agents are asked for again: they change seldom (PT-13).
const AGENTS_EVERY: Duration = Duration::from_secs(60);

/// How often core is asked what the agents are up to (ListAvailable): it takes core 4–5 s, so a running or idle up to
/// 30 s old will do (shipwright's review, thread 4555 [28142]). Only while a screen shows the agents.
const SEEN_EVERY: Duration = Duration::from_secs(30);

/// An agent not active for this long, nor at work or in a session now, is folded away as quiet (shipwright's review,
/// [28142]: "@agentgone, last seen 9 Oct, shouldn't be on the first screen").
const QUIET: i64 = 7 * 86_400;

/// How often this machine's sessions are asked of its node again (Chat).
const LOCAL_EVERY: Duration = Duration::from_secs(2);

/// How often an open session's screen is drawn again: as the apps' session terminals do (terminals.rs).
const PAINT: Duration = Duration::from_millis(120);

/// Whether plain `pm` opens the view: no words after it, its input and output both a terminal, and not in an
/// agent's session. Anything else is as before: help, or the command.
pub fn wanted(args: &[OsString], input_tty: bool, output_tty: bool, view: Option<&OsStr>) -> bool {
    args.len() == 1 && input_tty && output_tty && view != Some(OsStr::new(OFF.1))
}

/// [`wanted`], for this process.
pub fn here() -> bool {
    let args: Vec<OsString> = std::env::args_os().collect();
    wanted(&args, std::io::stdin().is_terminal(), std::io::stdout().is_terminal(), std::env::var_os(OFF.0).as_deref())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Overview,
    Agents,
    Chat,
    Runs,
    Needs,
    Projects,
    Activity,
    Machines,
}

const SCREENS: [Screen; 8] = [
    Screen::Overview,
    Screen::Agents,
    Screen::Chat,
    Screen::Runs,
    Screen::Needs,
    Screen::Projects,
    Screen::Activity,
    Screen::Machines,
];

impl Screen {
    fn name(self) -> &'static str {
        match self {
            Screen::Overview => "Overview",
            Screen::Agents => "Agents",
            Screen::Chat => "Chat",
            Screen::Runs => "Runs",
            Screen::Needs => "Needs you",
            Screen::Projects => "Projects",
            Screen::Activity => "Activity",
            Screen::Machines => "Machines",
        }
    }

    fn at(self) -> usize {
        SCREENS.iter().position(|s| *s == self).unwrap_or(0)
    }

    /// The screen `by` along, round the ends.
    fn step(self, by: isize) -> Screen {
        SCREENS[(self.at() as isize + by).rem_euclid(SCREENS.len() as isize) as usize]
    }

    /// What a screen that needs more than the node may read yet will show, and what it waits on.
    fn later(self) -> Option<(&'static str, &'static str)> {
        let reads = "Comes once core lets this machine read what an agent reads (PT-3, PT-6).";
        match self {
            Screen::Runs => Some(("Every run now and today, step by step.", reads)),
            Screen::Needs => Some((
                "Decisions, questions, approvals and failures waiting on you.",
                "Yours alone: it asks your phone once, read-only, when you open it (PT-3, PT-6).",
            )),
            Screen::Projects => Some(("Each project's progress, and what's in progress.", reads)),
            Screen::Activity => Some(("Everything that happened, newest first.", reads)),
            _ => None,
        }
    }
}

/// A machine as ListNodes says it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Machine {
    pub name: String,
    pub platform: String,
    pub version: String,
    /// On the stream now, or seen lately.
    pub up: bool,
    pub stream: bool,
    pub last_seen: Option<String>,
    pub disk_free_gb: Option<f64>,
    /// id, version, state
    pub extensions: Vec<(String, String, String)>,
    pub sessions: Vec<Session>,
    /// Who (an agent's handle, or a session's name), and the memory it uses in MB, the most first.
    pub usage: Vec<(String, f64)>,
}

/// An agent's one session on a machine.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    pub handle: String,
    pub state: String,
    pub since: Option<String>,
}

/// An agent in the registry (ListAgents): the machine it runs on, and how it's woken. Most have no session: their
/// node wakes them on a mention for a run that ends with the turn, so ListNodes' sessions alone miss them (PT-13).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Agent {
    pub handle: String,
    /// Its machine's name; empty: none.
    pub machine: String,
    /// Its node wakes it when it's mentioned.
    pub wakes: bool,
}

impl Agent {
    /// One of ListAgents' agents.
    pub fn from(a: &Value) -> Agent {
        Agent { handle: text(&a["handle"]), machine: text(&a["machine"]["name"]), wakes: a["wakes"] == true }
    }
}

/// What core says an agent is up to (ListAvailable): at work and on what, and when it was last active. It sees every
/// run, a DM's too.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    /// At work now: in a run, or its session using the board.
    pub working: bool,
    pub activity: String,
    pub last: Option<String>,
    /// Its account is out of usage (its client's limit), till then if its node said.
    pub out_of_usage: Option<Option<String>>,
}

impl Seen {
    /// One of ListAvailable's, by its handle.
    pub fn from(a: &Value) -> (String, Seen) {
        let seen = Seen {
            working: matches!(a["status"].as_str(), Some("STATUS_WORKING" | "STATUS_LIVE")),
            activity: one_line(&text(&a["activity"])),
            last: a["lastActiveAt"].as_str().map(str::to_string),
            out_of_usage: (a["outOfUsage"] == true).then(|| a["outOfUsageUntil"].as_str().map(str::to_string)),
        };
        (text(&a["member"]["name"]), seen)
    }
}

/// What an agent is doing, as the Agents tab says it, in the order it lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Doing {
    /// In a run, or its session at work.
    Running,
    /// Its session open in its node, not at work now.
    Resident,
    /// Nothing open: its node wakes it on a mention.
    Wakes,
}

/// A line of the Agents tab: an agent on its machine, and what it's doing.
#[derive(Debug, Clone)]
struct Row<'a> {
    handle: String,
    /// Its machine's name; empty: none.
    machine: String,
    doing: Doing,
    session: Option<&'a Session>,
    seen: Option<&'a Seen>,
    /// The memory its sessions and runs use on its machine.
    uses: Option<f64>,
}

impl Row<'_> {
    /// The word its line says: a session's own state, else what it's doing.
    fn word(&self) -> &str {
        match (self.session, self.doing) {
            (Some(s), _) => &s.state,
            (None, Doing::Running) => "running",
            (None, Doing::Resident) => "resident",
            (None, Doing::Wakes) => "wakes",
        }
    }

    /// Not active in a week, nor at work or in a session now: folded away till `a` shows all.
    fn quiet(&self, now: i64) -> bool {
        self.session.is_none() && self.doing == Doing::Wakes && self.last().is_none_or(|t| now - t >= QUIET)
    }

    /// When it was last active: its session's state's start, else core's word.
    fn when(&self, now: i64) -> String {
        if let Some(s) = self.session {
            return local_hhmm(s.since.as_deref());
        }
        self.last().map(|t| day_or_time(t, now)).unwrap_or_default()
    }

    fn last(&self) -> Option<i64> {
        self.seen.and_then(|s| s.last.as_deref()).and_then(epoch)
    }

    /// What it's doing, in a sentence or two: the picked line's, beside the list.
    fn about(&self, now: i64) -> Vec<String> {
        let on = if self.machine.is_empty() { String::new() } else { format!(" on {}", self.machine) };
        let activity = self.seen.map(|s| s.activity.as_str()).filter(|a| !a.is_empty());
        let last = match self.last() {
            Some(t) => format!("Last active {}.", day_or_time(t, now)),
            None => "Not active lately.".into(),
        };
        let mut out = vec![];
        match (self.session, self.doing) {
            (Some(s), _) => {
                out.push(format!("{} since {}, in its session{on}.", cap(&s.state), local_hhmm(s.since.as_deref())))
            }
            (None, Doing::Running) => out.push(format!("Running{on}, in a run: it ends with its turn.")),
            (None, _) => out.push(format!("Wakes on a mention{on}: each run ends with its turn.")),
        }
        match activity {
            Some(a) if self.doing == Doing::Running => out.push(format!("Now: {a}")),
            _ if self.doing != Doing::Running => out.push(last),
            _ => {}
        }
        if let Some(until) = self.seen.and_then(|s| s.out_of_usage.as_ref()) {
            let till = until.as_deref().map(|u| format!(" till {}", local_hhmm(Some(u)))).unwrap_or_default();
            out.push(format!("Its account is out of usage{till}: a mention gets no answer till then."));
        }
        out
    }
}

/// A line of the Chat tab: a session on this machine to open, or one of its agents with none.
#[derive(Debug, Clone)]
enum Talk<'a> {
    Session(&'a Local),
    Without(Row<'a>),
}

/// An agent's session on this machine, as its node's socket lists it (`session.list`): what Chat opens.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Local {
    /// Empty for a session whose agent the node doesn't know (it started while core was away).
    pub handle: String,
    /// Its keeper's id, which the screen and keys go by.
    pub pane: String,
    pub state: String,
    /// When it began (unix seconds).
    pub since: Option<f64>,
}

impl Local {
    /// One of `session.list`'s sessions.
    pub fn from(s: &Value) -> Local {
        Local {
            handle: text(&s["agent"]["name"]),
            pane: text(&s["pane"]),
            state: text(&s["state"]),
            since: s["since"].as_f64(),
        }
    }

    /// @handle, or its pane when the node doesn't know whose it is.
    fn who(&self) -> String {
        if self.handle.is_empty() {
            self.pane.clone()
        } else {
            format!("@{}", self.handle)
        }
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

impl Machine {
    /// One of ListNodes' nodes, its sessions' agents by handle from the answer's `linked` members.
    pub fn from(n: &Value, linked: &Value) -> Machine {
        let stream = n["via"] == "VIA_STREAM";
        // a session's agent: its reference's name (TYPES-20), else its linked member's handle, else its id
        let handle = |agent: &Value| match list(&linked["members"]).iter().find(|m| m["id"] == agent["id"]) {
            _ if agent["name"].as_str().is_some_and(|n| !n.is_empty()) => text(&agent["name"]),
            Some(m) => text(&m["handle"]),
            None => text(&agent["id"]),
        };
        Machine {
            name: text(&n["name"]),
            platform: text(&n["platform"]),
            version: text(&n["version"]),
            up: stream || n["online"] == true,
            stream,
            last_seen: n["lastSeenAt"].as_str().map(str::to_string),
            disk_free_gb: n["diskFreeGb"].as_f64(),
            extensions: list(&n["extensions"])
                .iter()
                .map(|e| (text(&e["id"]), text(&e["version"]), text(&e["state"])))
                .collect(),
            sessions: list(&n["sessions"])
                .iter()
                .map(|x| Session {
                    handle: handle(&x["agent"]),
                    state: text(&x["state"]).trim_start_matches("STATE_").to_lowercase(),
                    since: x["stateSince"].as_str().map(str::to_string),
                })
                .collect(),
            usage: list(&n["usage"]).iter().map(|u| (text(&u["who"]), u["ramMb"].as_f64().unwrap_or(0.0))).collect(),
        }
    }

    /// The memory an agent's session on it uses, as last measured.
    fn memory_of(&self, who: &str) -> Option<f64> {
        self.usage.iter().find(|(w, _)| w == who).map(|(_, mb)| *mb)
    }
}

/// Memory in MB, as people read it.
fn memory(mb: f64) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// What the view shows, and what it's on: the machines from the last ask, and the screen and line picked.
pub struct View {
    screen: Screen,
    machines: Vec<Machine>,
    picked: usize,
    keys: bool,
    /// This machine's name.
    here: String,
    /// What the last ask got: when it answered, or what went wrong.
    news: Result<String, String>,
    /// Every agent in the registry, and what core says each is up to, by handle, from the last ask (PT-13).
    agents: Vec<Agent>,
    seen: std::collections::HashMap<String, Seen>,
    /// This machine's sessions, from its node, and what went wrong asking (Chat).
    local: Vec<Local>,
    local_news: Option<String>,
    /// A session Enter picked, for [`run`] to open (its pane and who).
    open: Option<(String, String)>,
    /// The quiet agents shown too (`a`), not folded into one line.
    all: bool,
    /// Now, in unix seconds: what's quiet goes by it.
    clock: fn() -> i64,
}

impl View {
    pub fn new(here: &str) -> View {
        View {
            screen: Screen::Overview,
            machines: vec![],
            picked: 0,
            keys: false,
            here: here.to_string(),
            news: Ok("asking…".into()),
            agents: vec![],
            seen: Default::default(),
            local: vec![],
            local_news: None,
            open: None,
            all: false,
            clock: now,
        }
    }

    /// Whether the screen shows the agents, so [`follow`] asks core what they're up to (shipwright's review, [28142]).
    pub fn shows_agents(&self) -> bool {
        matches!(self.screen, Screen::Overview | Screen::Agents | Screen::Chat)
    }

    /// What the node said this machine's sessions are (`session.list`'s answer). A failed ask keeps the ones from
    /// before, and says why.
    pub fn took_local(&mut self, got: Result<Value, String>) {
        // the pick stays on its line as the list is sorted again, so Enter opens the one it showed (pm-cli's review,
        // [25757])
        let picked = self.picked_key();
        match got {
            Ok(answer) => {
                self.local = list(&answer["sessions"]).iter().map(Local::from).collect();
                self.local.sort_by_key(|l| (l.state != "working", l.handle.is_empty(), l.who()));
                self.local_news = None;
            }
            Err(e) => self.local_news = Some(e),
        }
        self.repick(picked);
    }

    /// The session Enter picked on Chat, once.
    pub fn take_open(&mut self) -> Option<(String, String)> {
        self.open.take()
    }

    /// Something to say after a session was open: why it closed, in the news.
    pub fn said(&mut self, what: Result<String, String>) {
        self.news = what;
    }

    /// What the last ask got ([`follow`]'s: ListNodes' answer, with the registry's `agents` and what core says each
    /// is up to, `available`; or why those couldn't be read, `unread`), at `at` (HH:MM). A failed ask keeps everything
    /// from before.
    pub fn took(&mut self, got: Result<Value, String>, at: &str) {
        let picked = self.picked_key();
        match got {
            Ok(answer) => {
                self.machines = list(&answer["nodes"]).iter().map(|n| Machine::from(n, &answer["linked"])).collect();
                // the agents from before when they couldn't be read this time, and why
                self.news = match answer["unread"].as_str() {
                    Some(why) => Err(why.to_string()),
                    None => {
                        self.agents = list(&answer["agents"]).iter().map(Agent::from).collect();
                        self.seen = list(&answer["available"]).iter().map(Seen::from).collect();
                        Ok(format!("updated {at}"))
                    }
                };
            }
            Err(e) => self.news = Err(e),
        }
        self.repick(picked);
    }

    #[cfg(test)]
    fn screen(&self) -> Screen {
        self.screen
    }

    /// The machine ListNodes says has this name.
    fn machine(&self, name: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// Every agent on every machine, at work first: each in the registry, with its session or without; and a
    /// session whose agent isn't in it (PT-13: the sessions alone left out every agent a mention wakes). Not one with
    /// nothing open that a mention doesn't wake: it was despawned (shipwright's review, [28142]).
    fn every_row(&self) -> Vec<Row<'_>> {
        let mut all: Vec<Row> = self
            .agents
            .iter()
            .filter_map(|a| {
                let m = self.machine(&a.machine);
                let session = m.and_then(|m| m.sessions.iter().find(|s| s.handle == a.handle));
                let seen = self.seen.get(&a.handle);
                let doing = match session {
                    Some(s) if s.state == "working" => Doing::Running,
                    Some(_) => Doing::Resident,
                    None if seen.is_some_and(|s| s.working) => Doing::Running,
                    None if a.wakes => Doing::Wakes,
                    None => return None,
                };
                let machine = m.map_or_else(|| a.machine.clone(), |m| m.name.clone());
                let uses = m.and_then(|m| m.memory_of(&a.handle));
                Some(Row { handle: a.handle.clone(), machine, doing, session, seen, uses })
            })
            .collect();
        for m in &self.machines {
            for s in m.sessions.iter().filter(|s| !self.agents.iter().any(|a| a.handle == s.handle)) {
                all.push(Row {
                    handle: s.handle.clone(),
                    machine: m.name.clone(),
                    doing: if s.state == "working" { Doing::Running } else { Doing::Resident },
                    session: Some(s),
                    seen: self.seen.get(&s.handle),
                    uses: m.memory_of(&s.handle),
                });
            }
        }
        all.sort_by(|a, b| (a.doing, &a.handle, &a.machine).cmp(&(b.doing, &b.handle, &b.machine)));
        all
    }

    /// The agents the screens list: [`View::every_row`], the quiet ones left out unless `a` shows all.
    fn rows(&self) -> Vec<Row<'_>> {
        let now = (self.clock)();
        let mut rows = self.every_row();
        if !self.all {
            rows.retain(|r| !r.quiet(now));
        }
        rows
    }

    /// How many agents are quiet: this machine's on Chat, everyone's elsewhere.
    fn quiet(&self) -> usize {
        let now = (self.clock)();
        match self.screen {
            Screen::Chat => self.without_session(self.every_row()).filter(|r| r.quiet(now)).count(),
            _ => self.every_row().iter().filter(|r| r.quiet(now)).count(),
        }
    }

    /// The line that stands for the quiet agents: folded, or shown above it.
    fn fold_line(&self) -> Option<Line<'static>> {
        let n = self.quiet();
        let words =
            if self.all { format!("{n} quiet shown · a folds them") } else { format!("+{n} quiet · a shows all") };
        (n > 0).then(|| Line::from(words).style(Style::new().fg(Color::DarkGray)))
    }

    /// Of `rows`, this machine's agents with no session of its node's to open: Chat's second half.
    fn without_session<'a>(&'a self, rows: Vec<Row<'a>>) -> impl Iterator<Item = Row<'a>> + 'a {
        let here = self.machine(&self.here).map_or(self.here.as_str(), |m| m.name.as_str());
        rows.into_iter()
            .filter(move |r| r.machine.eq_ignore_ascii_case(here))
            .filter(move |r| !self.local.iter().any(|l| l.handle == r.handle))
    }

    /// Chat's lines: this machine's sessions, which Enter opens, then its other agents, which have none to open.
    fn talks(&self) -> Vec<Talk<'_>> {
        let mut out: Vec<Talk> = self.local.iter().map(Talk::Session).collect();
        out.extend(self.without_session(self.rows()).map(Talk::Without));
        out
    }

    /// How many lines the screen's list has.
    fn lines(&self) -> usize {
        match self.screen {
            Screen::Machines => self.machines.len(),
            Screen::Agents => self.rows().len(),
            Screen::Chat => self.talks().len(),
            _ => 0,
        }
    }

    /// What the picked line is, to find it again once its list is sorted again: a machine's name, an agent on its
    /// machine, or a session's pane.
    fn picked_key(&self) -> Option<String> {
        match self.screen {
            Screen::Machines => self.machines.get(self.picked).map(|m| m.name.clone()),
            Screen::Agents => self.rows().get(self.picked).map(|r| format!("@{}@{}", r.handle, r.machine)),
            Screen::Chat => self.talks().get(self.picked).map(talk_key),
            _ => None,
        }
    }

    /// The pick back on the line it was on ([`View::picked_key`]), else as near as the list allows.
    fn repick(&mut self, key: Option<String>) {
        let at = key.and_then(|k| match self.screen {
            Screen::Machines => self.machines.iter().position(|m| m.name == k),
            Screen::Agents => self.rows().iter().position(|r| format!("@{}@{}", r.handle, r.machine) == k),
            Screen::Chat => self.talks().iter().position(|t| talk_key(t) == k),
            _ => None,
        });
        if let Some(at) = at {
            self.picked = at;
        }
        self.picked = self.picked.min(self.lines().saturating_sub(1));
    }

    /// A key: false when it quits the view.
    pub fn key(&mut self, k: KeyEvent) -> bool {
        if k.kind != KeyEventKind::Press {
            return true;
        }
        match k.code {
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return false,
            KeyCode::Char('q') => return false,
            KeyCode::Char('?') => self.keys = !self.keys,
            KeyCode::Esc => self.keys = false,
            KeyCode::Tab => self.go(self.screen.step(1)),
            KeyCode::BackTab => self.go(self.screen.step(-1)),
            KeyCode::Char('j') | KeyCode::Down => self.picked = (self.picked + 1).min(self.lines().saturating_sub(1)),
            KeyCode::Char('k') | KeyCode::Up => self.picked = self.picked.saturating_sub(1),
            // the quiet agents, shown or folded: the pick stays on its line
            KeyCode::Char('a') if self.shows_agents() => {
                let picked = self.picked_key();
                self.all = !self.all;
                self.repick(picked);
            }
            // only a session opens: an agent with none says so beside the list
            KeyCode::Enter if self.screen == Screen::Chat => {
                if let Some(Talk::Session(l)) = self.talks().get(self.picked) {
                    self.open = Some((l.pane.clone(), l.who()));
                }
            }
            _ => {}
        }
        true
    }

    fn go(&mut self, screen: Screen) {
        self.screen = screen;
        self.picked = 0;
    }

    pub fn draw(&self, f: &mut Frame) {
        let [top, tabs, body, bottom] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
                .areas(f.area());
        self.top(f, top);
        let names: Vec<&str> = SCREENS.iter().map(|s| s.name()).collect();
        f.render_widget(
            Tabs::new(names)
                .select(self.screen.at())
                .divider(" ")
                .style(Style::new().fg(Color::Gray))
                .highlight_style(Style::new().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD)),
            tabs,
        );
        match self.screen {
            Screen::Overview => self.overview(f, body),
            Screen::Agents => self.agents(f, body),
            Screen::Chat => self.chat(f, body),
            Screen::Machines => self.machines(f, body),
            other => {
                let (shows, waits) = other.later().unwrap_or(("", ""));
                later_box(f, body, other.name(), shows, waits)
            }
        }
        self.bottom(f, bottom);
        if self.keys {
            keys(f, body);
        }
    }

    fn top(&self, f: &mut Frame, area: Rect) {
        let up = self.machines.iter().filter(|m| m.up).count();
        let left = Line::from(vec![
            Span::styled(" Pointman", Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(format!(" · on {}", self.here)),
        ]);
        let right = Line::from(format!("{} machines · {up} up ", self.machines.len())).right_aligned();
        f.render_widget(Paragraph::new(left), area);
        f.render_widget(Paragraph::new(right), area);
    }

    fn bottom(&self, f: &mut Frame, area: Rect) {
        let hint = if self.screen == Screen::Chat {
            " tab/⇧tab screens  j/k move  enter open  ? keys  q quit"
        } else {
            " tab/⇧tab screens  j/k move  ? keys  q quit"
        };
        let hint = Line::from(hint).style(Style::new().fg(Color::Gray));
        let news = match &self.news {
            Ok(n) => Line::from(format!("{n} ")).style(Style::new().fg(Color::Gray)),
            Err(e) => Line::from(format!("{} ", one_line(e))).style(Style::new().fg(Color::Red)),
        };
        // the news after the keys, cut short rather than over them
        let [keys, rest] =
            Layout::horizontal([Constraint::Length(hint.width() as u16 + 2), Constraint::Min(0)]).areas(area);
        f.render_widget(Paragraph::new(hint), keys);
        f.render_widget(Paragraph::new(news.right_aligned()), rest);
    }

    fn overview(&self, f: &mut Frame, area: Rect) {
        let [left, right] = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(area);
        let [machines, agents] =
            Layout::vertical([Constraint::Length(self.machines.len() as u16 + 2), Constraint::Min(3)]).areas(left);
        let [needs, runs, activity] =
            Layout::vertical([Constraint::Ratio(1, 3), Constraint::Ratio(1, 3), Constraint::Ratio(1, 3)]).areas(right);
        let lines: Vec<Line> = self.machines.iter().map(machine_line).collect();
        f.render_widget(Paragraph::new(lines).block(boxed("Machines")), machines);
        let rows = self.rows();
        let running = rows.iter().filter(|r| r.doing == Doing::Running).count();
        let now = (self.clock)();
        let lines: Vec<Line> = rows.iter().map(|r| row_line(r, now)).chain(self.fold_line()).collect();
        // the box shows its top: how many are folded away, in its title too
        let mut title = format!("Agents · {running} of {} running", rows.len());
        if !self.all && self.quiet() > 0 {
            title.push_str(&format!(" · +{} quiet", self.quiet()));
        }
        f.render_widget(Paragraph::new(lines).block(boxed(&title)), agents);
        for (screen, area) in [(Screen::Needs, needs), (Screen::Runs, runs), (Screen::Activity, activity)] {
            let (_, waits) = screen.later().unwrap_or(("", ""));
            let text = Paragraph::new(Line::from(waits).style(Style::new().fg(Color::DarkGray)))
                .wrap(Wrap { trim: true })
                .block(boxed(screen.name()));
            f.render_widget(text, area);
        }
    }

    fn agents(&self, f: &mut Frame, area: Rect) {
        let [left, right] = Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(area);
        let rows = self.rows();
        let now = (self.clock)();
        let items: Vec<ListItem> =
            rows.iter().map(|r| ListItem::new(row_line(r, now))).chain(self.fold_line().map(ListItem::new)).collect();
        let running = rows.iter().filter(|r| r.doing == Doing::Running).count();
        let title = format!("Agents · {running} of {} running", rows.len());
        picked_list(f, left, &title, items, (!rows.is_empty()).then_some(self.picked));
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines = vec![];
        if let Some(r) = rows.get(self.picked) {
            lines.push(Line::from(Span::styled(format!("@{}", r.handle), Style::new().add_modifier(Modifier::BOLD))));
            lines.extend(r.about(now).into_iter().map(Line::from));
            if let Some(mb) = r.uses {
                lines.push(Line::from(format!("Uses {}.", memory(mb))));
            }
            lines.push(Line::from(""));
            lines.push(Line::from("Its live steps come with its runs (PT-6).").style(dim));
        } else if self.quiet() > 0 {
            lines.push(Line::from("No agent has been active this week: a shows them.").style(dim));
        } else {
            lines.push(Line::from("No agents yet.").style(dim));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed("")), right);
    }

    /// This machine's agents: its sessions, from its node alone, which Enter opens; then the agents a mention wakes,
    /// from the board, which have none to open.
    fn chat(&self, f: &mut Frame, area: Rect) {
        let [left, right] = Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(area);
        let talks = self.talks();
        let now = (self.clock)();
        let items: Vec<ListItem> = talks
            .iter()
            .map(|t| match t {
                Talk::Session(l) => ListItem::new(local_line(l)),
                Talk::Without(r) => ListItem::new(without_line(r, now)),
            })
            .chain(self.fold_line().map(ListItem::new))
            .collect();
        picked_list(f, left, &format!("Agents on {}", self.here), items, (!talks.is_empty()).then_some(self.picked));
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines = vec![];
        match talks.get(self.picked) {
            Some(Talk::Session(l)) => {
                lines.push(Line::from(Span::styled(l.who(), Style::new().add_modifier(Modifier::BOLD))));
                lines.push(Line::from(format!("{} since {}", or_q(&l.state), since(l.since))));
                lines.push(Line::from(""));
                lines.push(Line::from(format!(
                    "Enter opens {}'s session here, live: you type into it as in its own terminal.",
                    l.who()
                )));
                lines.push(Line::from("Ctrl-] then . comes back here."));
            }
            Some(Talk::Without(r)) => {
                let who = format!("@{}", r.handle);
                lines.push(Line::from(Span::styled(who.clone(), Style::new().add_modifier(Modifier::BOLD))));
                lines.extend(r.about(now).into_iter().map(Line::from));
                lines.push(Line::from(""));
                lines.push(Line::from(match (r.session, r.doing) {
                    (Some(_), _) => "Its session is open, but this machine's node didn't list it to open.".to_string(),
                    (None, Doing::Running) => {
                        format!("No session to open: a run has nothing to type into. Mention {who} on the board to reach it.")
                    }
                    (None, _) => format!("No session to open. Mention {who} on the board: it wakes for a run there."),
                }));
                lines.push(Line::from(""));
                lines.push(Line::from("From the board, as it last answered.").style(dim));
            }
            None if self.local_news.is_none() && self.quiet() > 0 => {
                lines.push(Line::from("No agent here has been active this week: a shows them.").style(dim))
            }
            None if self.local_news.is_none() => lines.push(Line::from("No agent is on this machine.").style(dim)),
            None => {}
        }
        if let Some(e) = &self.local_news {
            lines.push(Line::from(""));
            lines.push(Line::from(one_line(e)).style(Style::new().fg(Color::Red)));
        }
        if matches!(talks.get(self.picked), Some(Talk::Session(_)) | None) {
            lines.push(Line::from(""));
            lines.push(Line::from("From this machine's node alone: it works when the board doesn't.").style(dim));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed("")), right);
    }

    fn machines(&self, f: &mut Frame, area: Rect) {
        let [left, right] = Layout::horizontal([Constraint::Percentage(38), Constraint::Percentage(62)]).areas(area);
        let items: Vec<ListItem> = self.machines.iter().map(|m| ListItem::new(machine_name(m))).collect();
        let picked = (!items.is_empty()).then_some(self.picked);
        picked_list(f, left, "Machines", items, picked);
        let Some(m) = self.machines.get(self.picked) else {
            f.render_widget(Paragraph::new("No machines yet.").block(boxed("")), right);
            return;
        };
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines = vec![Line::from(Span::styled(m.name.clone(), Style::new().add_modifier(Modifier::BOLD)))];
        let state = if m.stream {
            "online, on the stream".to_string()
        } else if m.up {
            "online".to_string()
        } else {
            format!("last seen {}", local_hhmm(m.last_seen.as_deref()))
        };
        let mut about = vec![state, format!("Pointman {}", or_q(&m.version))];
        if !m.platform.is_empty() {
            about.push(m.platform.clone());
        }
        let mut spans = vec![Span::raw(about.join(" · "))];
        if let Some(gb) = m.disk_free_gb {
            let style = if gb < LOW_DISK_GB { Style::new().fg(Color::Red) } else { Style::new() };
            spans.push(Span::styled(format!(" · {gb:.0} GB free"), style));
        }
        lines.push(Line::from(spans));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled("Extensions", dim)));
        if m.extensions.is_empty() {
            lines.push(Line::from("none"));
        }
        // a line per state, failed ones first: a machine with twenty still shows its sessions below
        let mut states: Vec<&str> = m.extensions.iter().map(|(_, _, state)| state.as_str()).collect();
        states.sort_by_key(|s| (*s != "failed", *s != "running", s.to_string()));
        states.dedup();
        for state in states {
            let these: Vec<String> = m
                .extensions
                .iter()
                .filter(|(_, _, s)| s == state)
                .map(|(id, version, _)| format!("{id} {}", or_q(version)))
                .collect();
            let style = if state == "failed" { Style::new().fg(Color::Red) } else { Style::new() };
            lines.push(Line::from(vec![
                Span::styled(format!("{}: ", or_q(state)), style.add_modifier(Modifier::BOLD)),
                Span::styled(these.join(", "), style),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled("Sessions", dim)));
        if m.sessions.is_empty() {
            lines.push(Line::from("none"));
        }
        for s in &m.sessions {
            let uses = m.memory_of(&s.handle).map(|mb| format!(" · {}", memory(mb))).unwrap_or_default();
            lines.push(Line::from(format!("@{} {} since {}{uses}", s.handle, s.state, local_hhmm(s.since.as_deref()))));
        }
        let others: Vec<&(String, f64)> =
            m.usage.iter().filter(|(who, _)| !m.sessions.iter().any(|s| &s.handle == who)).collect();
        if !others.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("Other Claude Code sessions", dim)));
            for (who, mb) in others {
                lines.push(Line::from(format!("{who} · {}", memory(*mb))));
            }
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed("")), right);
    }
}

fn boxed(title: &str) -> Block<'_> {
    let b = Block::bordered().border_style(Style::new().fg(Color::DarkGray));
    if title.is_empty() {
        b
    } else {
        b.title(format!(" {title} "))
    }
}

/// A list with its picked line lit; none lit when it has nothing to pick (a fold line alone).
fn picked_list(f: &mut Frame, area: Rect, title: &str, items: Vec<ListItem>, picked: Option<usize>) {
    let mut state = ListState::default().with_selected(picked);
    let list = List::new(items)
        .block(boxed(title))
        .highlight_style(Style::new().bg(Color::DarkGray).add_modifier(Modifier::BOLD));
    f.render_stateful_widget(list, area, &mut state);
}

/// ● name version, green when it's up.
fn machine_line(m: &Machine) -> Line<'static> {
    let dot = if m.up {
        Span::styled("● ", Style::new().fg(Color::Green))
    } else {
        Span::styled("○ ", Style::new().fg(Color::DarkGray))
    };
    let seen = if m.up { String::new() } else { format!("  seen {}", local_hhmm(m.last_seen.as_deref())) };
    Line::from(vec![dot, Span::raw(format!("{:<20} {}{seen}", m.name, or_q(&m.version)))])
}

/// ● name, and when it was last seen if it isn't up.
fn machine_name(m: &Machine) -> Line<'static> {
    let mut line = machine_line(m);
    line.spans[1] = Span::raw(if m.up {
        m.name.clone()
    } else {
        format!("{:<20} seen {}", m.name, local_hhmm(m.last_seen.as_deref()))
    });
    line
}

/// @handle what it's doing, since when, on its machine.
fn row_line(r: &Row, now: i64) -> Line<'static> {
    let style = match (r.doing, r.word()) {
        (Doing::Running, _) => Style::new().fg(Color::Yellow),
        (_, "blocked" | "asking" | "waiting") => Style::new().fg(Color::Magenta),
        (Doing::Resident, _) => Style::new().fg(Color::Gray),
        _ => Style::new().fg(Color::DarkGray),
    };
    Line::from(vec![
        Span::raw(format!("@{:<14} ", r.handle)),
        Span::styled(format!("{:<8}", r.word()), style),
        Span::raw(format!(" {:<6} {}", r.when(now), or_q(&r.machine))),
    ])
}

/// @handle what it's doing, and that it has no session to open: an agent on this machine, on Chat.
fn without_line(r: &Row, now: i64) -> Line<'static> {
    let style =
        if r.doing == Doing::Running { Style::new().fg(Color::Yellow) } else { Style::new().fg(Color::DarkGray) };
    Line::from(vec![
        Span::styled(format!("{:<16} ", format!("@{}", r.handle)), Style::new().fg(Color::Gray)),
        Span::styled(format!("{:<8}", r.word()), style),
        Span::styled(format!(" {:<6} no session", r.when(now)), Style::new().fg(Color::DarkGray)),
    ])
}

/// A Chat line's key, to keep the pick on it: a session's pane, else the agent's handle.
fn talk_key(t: &Talk) -> String {
    match t {
        Talk::Session(l) => l.pane.clone(),
        Talk::Without(r) => format!("@{}", r.handle),
    }
}

/// A time (unix seconds) as HH:MM when it's today here, else its day: "29 Oct".
fn day_or_time(t: i64, now: i64) -> String {
    match (local_day(t), local_day(now)) {
        (Some(day), Some(today)) if day == today => hhmm(t),
        (Some((_, month, d)), _) => {
            const MONTHS: [&str; 12] =
                ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            format!("{d} {}", MONTHS[month.clamp(0, 11) as usize])
        }
        _ => "?".into(),
    }
}

/// A time's day here: its year, month (0 for January) and day of the month.
fn local_day(t: i64) -> Option<(i32, i32, i32)> {
    let t = t as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (!unsafe { libc::localtime_r(&t, &mut tm) }.is_null()).then_some((tm.tm_year, tm.tm_mon, tm.tm_mday))
}

/// A word with its first letter a capital, to start a sentence.
fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// @handle state since HH:MM, a session on this machine.
fn local_line(l: &Local) -> Line<'static> {
    let style = match l.state.as_str() {
        "working" => Style::new().fg(Color::Yellow),
        "blocked" => Style::new().fg(Color::Magenta),
        "exited" | "missing" => Style::new().fg(Color::DarkGray),
        _ => Style::new().fg(Color::Gray),
    };
    Line::from(vec![
        Span::raw(format!("{:<16} ", l.who())),
        Span::styled(format!("{:<8}", l.state), style),
        Span::raw(format!(" {}", since(l.since))),
    ])
}

/// When a session began (unix seconds), as HH:MM here.
fn since(t: Option<f64>) -> String {
    t.map(|t| hhmm(t as i64)).unwrap_or_else(|| "?".into())
}

fn later_box(f: &mut Frame, area: Rect, title: &str, shows: &str, waits: &str) {
    let lines = vec![
        Line::from(shows.to_string()),
        Line::from(""),
        Line::from(waits.to_string()).style(Style::new().fg(Color::DarkGray)),
    ];
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed(title)), area);
}

/// The keys, over the screen.
fn keys(f: &mut Frame, area: Rect) {
    let rows = [
        ("tab · ⇧tab", "Next or previous screen"),
        ("j k or arrows", "Move up and down"),
        ("enter", "Chat: open the session, live"),
        ("a", "Agents: show or fold the quiet ones"),
        ("ctrl-] .", "In a session: back here"),
        ("? · esc", "These keys · close them"),
        ("q · ctrl-c", "Quit"),
    ];
    let mut lines: Vec<Line> = rows.iter().map(|(k, d)| Line::from(format!("{k:<15}{d}"))).collect();
    lines.push(Line::from(""));
    lines.push(Line::from("Acting from the view comes later (PT-7).").style(Style::new().fg(Color::DarkGray)));
    let (w, h) = (52.min(area.width), (lines.len() as u16 + 2).min(area.height));
    let at = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    f.render_widget(Clear, at);
    f.render_widget(Paragraph::new(lines).block(boxed("Keys")), at);
}

fn or_q(s: &str) -> &str {
    if s.is_empty() {
        "?"
    } else {
        s
    }
}

fn one_line(s: &str) -> String {
    s.lines().next().unwrap_or("").to_string()
}

/// A slow ask's last answer, and when it was asked: asked again only once its time has gone by, answered or not,
/// so a struggling core isn't asked faster.
#[derive(Default)]
struct Slow {
    asked: Option<Instant>,
    got: Vec<Value>,
    failed: Option<String>,
}

impl Slow {
    /// `ask`ed, if `every` has gone by since it last was.
    fn ask(&mut self, every: Duration, ask: impl FnOnce() -> Result<Vec<Value>>) {
        if self.asked.is_some_and(|t| t.elapsed() < every) {
            return;
        }
        self.asked = Some(Instant::now());
        match ask() {
            Ok(got) => (self.got, self.failed) = (got, None),
            Err(e) => self.failed = Some(format!("{e:#}")),
        }
    }
}

/// Asks for the machines every few seconds, as this machine's node, while the view is open; and, while a screen shows
/// the agents (`shown`), the registry's each minute and what core says each is up to every 30 s.
fn follow(tx: mpsc::Sender<Result<Value, String>>, shown: Arc<AtomicBool>) {
    let mut ws: Option<String> = None;
    let (mut agents, mut seen) = (Slow::default(), Slow::default());
    loop {
        let got = (|| -> Result<Value> {
            let board = super::board()?;
            let core = api::Core::with_timeout(&board.server, &board.token, Duration::from_secs(10))?;
            let ws = match &ws {
                Some(ws) => ws.clone(),
                None => ws.insert(api::workspace(&core)?).clone(),
            };
            // a page holds 200, more machines than a workspace has
            let req = json!({"workspace": {"id": ws}, "page": {"limit": 200}});
            let mut answer = super::typed::call(&core, "NodeService.ListNodes", req.clone())?;
            // and every agent, with what core says each is up to (a run, a DM's too): a node's sessions are only its
            // resident agents' (PT-13). Not reading them is said, and the machines still show.
            if shown.load(Ordering::Relaxed) {
                use super::typed::every;
                agents.ask(AGENTS_EVERY, || every(&core, "AgentService.ListAgents", req.clone(), "agents"));
                seen.ask(SEEN_EVERY, || every(&core, "AvailableService.ListAvailable", req, "available"));
            }
            (answer["agents"], answer["available"]) = (json!(agents.got), json!(seen.got));
            if let Some(e) = agents.failed.as_ref().or(seen.failed.as_ref()) {
                answer["unread"] = json!(format!("the agents: {e}"));
            }
            Ok(answer)
        })();
        if tx.send(got.map_err(|e| format!("{e:#}"))).is_err() {
            return;
        }
        std::thread::sleep(EVERY);
    }
}

/// Asks this machine's node for its sessions every few seconds, on its socket (Chat): no core in the path.
fn follow_local(tx: mpsc::Sender<Result<Value, String>>) {
    let node = super::agents::Socket(crate::config::default_socket());
    loop {
        let got = node.ask_within(&json!({"op": "session.list"}), Duration::from_secs(10));
        if tx.send(got.map_err(|e| format!("{e:#}"))).is_err() {
            return;
        }
        std::thread::sleep(LOCAL_EVERY);
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// One connection to this machine's node, kept open: a line asked and its answer read, many times a second while a
/// session is open. A connection the node closed (it restarted meanwhile) is asked again on a new one, once; a slow
/// answer never is, since keys sent twice are typed twice (pm-cli's review, thread 4555 [25757]).
struct NodeLine {
    path: std::path::PathBuf,
    conn: Option<(UnixStream, BufReader<UnixStream>)>,
}

impl NodeLine {
    fn new(path: &Path) -> NodeLine {
        NodeLine { path: path.to_path_buf(), conn: None }
    }

    fn ask(&mut self, mut line: Value) -> Result<Value, String> {
        line["id"] = json!(1);
        let mut again = true;
        loop {
            if self.conn.is_none() {
                let s = UnixStream::connect(&self.path)
                    .map_err(|_| format!("this machine's node isn't running (nothing on {})", self.path.display()))?;
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let r = BufReader::new(s.try_clone().map_err(|e| format!("the node's socket: {e}"))?);
                self.conn = Some((s, r));
            }
            let (w, r) = self.conn.as_mut().expect("connected above");
            let mut got = String::new();
            match writeln!(w, "{line}").and_then(|_| r.read_line(&mut got)) {
                Ok(n) if n > 0 => {
                    let v: Value = serde_json::from_str(&got).map_err(|e| format!("the node's answer: {e}"))?;
                    return match v["error"].as_str() {
                        Some(e) => Err(e.to_string()),
                        None => Ok(v),
                    };
                }
                Ok(_) if again => (again, self.conn) = (false, None),
                Err(e) if again && closed(&e) => (again, self.conn) = (false, None),
                Ok(_) => {
                    self.conn = None;
                    return Err("the node closed its socket".into());
                }
                // too slow, or worse: not asked again, and a late answer isn't read as the next line's
                Err(e) => {
                    self.conn = None;
                    return Err(match e.kind() {
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                            "this machine's node didn't answer within 10 s".to_string()
                        }
                        _ => format!("the node's socket: {e}"),
                    });
                }
            }
        }
    }
}

/// The socket was closed under it (the node went away), rather than slow to answer.
fn closed(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(e.kind(), BrokenPipe | ConnectionReset | ConnectionAborted | NotConnected | UnexpectedEof)
}

/// Keys for a session: a paste's brackets taken out when its program doesn't take them, so they don't go in as
/// text (the view turns bracketed paste on in this terminal while a session is open).
fn for_session(keys: String, paste: bool) -> String {
    if paste {
        keys
    } else {
        keys.replace("\x1b[200~", "").replace("\x1b[201~", "")
    }
}

/// Whether a key is waiting on this terminal, within `wait`.
fn readable(wait: Duration) -> bool {
    let mut fd = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
    // SAFETY: poll reads and writes only the one pollfd it's given, for at most `wait`
    let n = unsafe { libc::poll(&mut fd, 1, wait.as_millis().min(i32::MAX as u128) as libc::c_int) };
    n > 0 && fd.revents & (libc::POLLIN | libc::POLLHUP) != 0
}

/// The rows a terminal `height` high shows of a session's screen: all of it, or its bottom (where its prompt is).
fn window(rows: Vec<String>, height: u16) -> Vec<String> {
    let h = height.max(1) as usize;
    if rows.len() > h {
        rows[rows.len() - h..].to_vec()
    } else {
        rows
    }
}

/// A session on this machine open here, live, till Ctrl-] then . or its end: its screen drawn as the node keeps it,
/// and every key typed into it as it is, as the apps' session terminals do (terminals.rs), with nothing going to
/// core (PT-12). What to say back in the view: why it closed.
fn live(node: &Path, pane: &str, who: &str) -> Result<String, String> {
    use super::attach::{Escapes, Typed};
    use crate::terminals::{repaint, rows_of, take_utf8};
    let mut line = NodeLine::new(node);
    let mut out = std::io::stdout();
    // its rows cut at the edge rather than wrapped onto the next, a paste bracketed so its newlines don't send it,
    // and the window saying whose it is (its own title kept, to put back after)
    let _ = write!(out, "\x1b[?7l\x1b[?2004h\x1b[22;0t\x1b]0;pm · {who}\x07");
    let mut escapes = Escapes::default();
    let mut carry: Vec<u8> = vec![];
    let mut shown: Option<Vec<String>> = None;
    let mut size = ratatui::crossterm::terminal::size().unwrap_or((80, 24));
    // the session's own size, and whether its program takes a bracketed paste, as the node last said
    let (mut theirs, mut paste) = ((0u64, 0u64), true);
    let mut painted: Option<Instant> = None;
    // how to get back, on its last row for a moment, and again after Ctrl-] and a key it doesn't know
    let mut hint_until = Some(Instant::now() + Duration::from_secs(3));
    let mut buf = [0u8; 4096];
    let why = 'open: loop {
        let wait = painted.map_or(Duration::ZERO, |t| PAINT.saturating_sub(t.elapsed()));
        if readable(wait) {
            let n = match std::io::stdin().read(&mut buf) {
                Ok(0) | Err(_) => break Ok(format!("back from {who}")),
                Ok(n) => n,
            };
            for typed in escapes.feed(&buf[..n]) {
                match typed {
                    Typed::Keys(bytes) => {
                        // a character split across two reads waits for its other half
                        carry.extend(bytes);
                        let keys = for_session(take_utf8(&mut carry), paste);
                        if keys.is_empty() {
                            continue;
                        }
                        match line.ask(json!({"op": "session.keys", "pane": pane, "keys": keys})) {
                            Ok(_) => {}
                            Err(e) if e.contains("has exited") => break 'open Ok(format!("{who}'s session ended")),
                            Err(e) => break 'open Err(e),
                        }
                    }
                    Typed::Close => break 'open Ok(format!("back from {who}")),
                    Typed::Help | Typed::ToggleKeys => hint_until = Some(Instant::now() + Duration::from_secs(3)),
                }
            }
        }
        if painted.is_some_and(|t| t.elapsed() < PAINT) {
            continue;
        }
        painted = Some(Instant::now());
        let got = match line.ask(json!({"op": "session.screen", "pane": pane})) {
            Ok(got) => got,
            Err(e) => break Err(e),
        };
        if matches!(got["state"].as_str(), Some("exited" | "missing")) {
            break Ok(format!("{who}'s session ended"));
        }
        paste = got["paste"].as_bool().unwrap_or(false);
        let now_theirs = (got["cols"].as_u64().unwrap_or(0), got["rows"].as_u64().unwrap_or(0));
        let now_size = ratatui::crossterm::terminal::size().unwrap_or(size);
        if now_size != size || now_theirs != theirs {
            (size, theirs, shown) = (now_size, now_theirs, None);
            // cut to fit: said for a moment, as how to get back is
            if theirs.0 > u64::from(size.0) || theirs.1 > u64::from(size.1) {
                hint_until = Some(Instant::now() + Duration::from_secs(3));
            }
        }
        let rows = window(rows_of(&text(&got["screen"])), size.1);
        if let Some(paint) = repaint(shown.as_deref(), &rows) {
            let _ = out.write_all(paint.as_bytes());
        }
        shown = Some(rows);
        match hint_until {
            Some(t) if Instant::now() < t => {
                let hint = hint_for(who, theirs, size);
                let _ = write!(out, "\x1b[{};1H\x1b[0m\x1b[2K\x1b[7m{hint}\x1b[0m", size.1);
                // that row is the hint's for now: drawn again once it goes
                if let Some(row) = shown.as_mut().and_then(|s| s.get_mut((size.1 as usize).saturating_sub(1))) {
                    row.clear();
                    row.push('\u{0}');
                }
            }
            Some(_) => {
                hint_until = None;
                let _ = write!(out, "\x1b[{};1H\x1b[0m\x1b[2K", size.1);
                shown = None;
            }
            None => {}
        }
        let _ = out.flush();
    };
    let _ = write!(out, "\x1b[?7h\x1b[?2004l\x1b[23;0t\x1b[0m\x1b[2J\x1b[?25h");
    let _ = out.flush();
    why
}

/// The line an open session's last row shows for a moment: how to get back, and that it's cut to fit when this
/// terminal is smaller than the session's (`theirs`: its columns and rows; `size`: this one's).
fn hint_for(who: &str, theirs: (u64, u64), size: (u16, u16)) -> String {
    let mut hint = format!(" {who} · Ctrl-] then . goes back to pm · Ctrl-] twice types one ");
    if theirs.0 > u64::from(size.0) || theirs.1 > u64::from(size.1) {
        hint.push_str(&format!("· session {}×{}, terminal {}×{}: cut to fit ", theirs.0, theirs.1, size.0, size.1));
    }
    hint
}

/// The view, till its person quits: the terminal as it was afterwards, whatever happened.
pub fn run() -> Result<()> {
    let here = super::board().map(|b| b.name).unwrap_or_else(|_| crate::config::short_hostname().unwrap_or_default());
    let (tx, rx) = mpsc::channel();
    let shown = Arc::new(AtomicBool::new(true));
    let asks = shown.clone();
    std::thread::spawn(move || follow(tx, asks));
    let (to_local, local) = mpsc::channel();
    std::thread::spawn(move || follow_local(to_local));
    let node = crate::config::default_socket();
    let mut term = ratatui::try_init()?;
    let mut view = View::new(&here);
    let ran = (|| -> Result<()> {
        loop {
            while let Ok(got) = rx.try_recv() {
                view.took(got, &hhmm(now()));
            }
            while let Ok(got) = local.try_recv() {
                view.took_local(got);
            }
            shown.store(view.shows_agents(), Ordering::Relaxed);
            term.draw(|f| view.draw(f))?;
            if event::poll(Duration::from_millis(200))? {
                if let Event::Key(k) = event::read()? {
                    if !view.key(k) {
                        return Ok(());
                    }
                }
            }
            if let Some((pane, who)) = view.take_open() {
                view.said(live(&node, &pane, &who));
                // live left the screen cleared: both buffers blank, so the next draw paints the whole view again.
                // (Terminal::clear asks the terminal where its cursor is first, which a terminal may never answer.)
                term.swap_buffers();
                term.swap_buffers();
            }
        }
    })();
    ratatui::restore();
    ran
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn os(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_plain_pm_on_a_terminal_outside_agents_sessions_opens_it() {
        assert!(wanted(&os(&["pm"]), true, true, None));
        assert!(wanted(&os(&["pm"]), true, true, Some(OsStr::new("on"))));
        assert!(!wanted(&os(&["pm", "nodes"]), true, true, None), "pm with words runs the command");
        assert!(!wanted(&os(&["pm", "--help"]), true, true, None));
        assert!(!wanted(&os(&["pm"]), false, true, None), "input from a pipe");
        assert!(!wanted(&os(&["pm"]), true, false, None), "output to a pipe");
        assert!(!wanted(&os(&["pm"]), true, true, Some(OsStr::new("off"))), "an agent's session");
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn tab_and_shift_tab_go_round_the_screens() {
        let mut v = View::new("studio");
        assert_eq!(v.screen(), Screen::Overview);
        assert!(v.key(key(KeyCode::Tab)));
        assert_eq!(v.screen(), Screen::Agents);
        v.key(key(KeyCode::Tab));
        assert_eq!(v.screen(), Screen::Chat);
        v.key(key(KeyCode::BackTab));
        v.key(key(KeyCode::BackTab));
        v.key(key(KeyCode::BackTab));
        assert_eq!(v.screen(), Screen::Machines, "back from the first is the last");
        v.key(key(KeyCode::Tab));
        assert_eq!(v.screen(), Screen::Overview);
        // digits are a decision's answers (James, [16848]), never a screen
        v.key(key(KeyCode::Char('3')));
        assert_eq!(v.screen(), Screen::Overview);
        assert!(!v.key(key(KeyCode::Char('q'))));
        assert!(!v.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    /// ListNodes' answer.
    fn nodes() -> Value {
        json!({"nodes": [
            {"id": "node_1", "name": "mac-m4", "machine": {"name": "mac-m4"}, "platform": "darwin",
             "version": "0.1.0", "via": "VIA_STREAM", "diskFreeGb": 212.4,
             "extensions": [{"id": "rota", "version": "0.13.1", "state": "running"},
                            {"id": "opendesign", "version": "0.1.1", "state": "failed"}],
             "sessions": [{"agent": {"id": "mem_7"}, "state": "STATE_WORKING", "stateSince": "2026-10-21T13:47:00Z"},
                          {"agent": {"id": "mem_9"}, "state": "STATE_IDLE", "stateSince": "2026-10-21T12:00:00Z"}],
             "usage": [{"who": "loupe", "agent": true, "ramMb": 2150.0, "procs": 9},
                       {"who": "a1b2c3d4", "ramMb": 480.0, "procs": 3}]},
            {"id": "node_2", "name": "jamess-macbook-air", "version": "0.1.0", "via": "VIA_HTTP",
             "lastSeenAt": "2026-10-21T13:21:00Z"},
        ], "linked": {"members": [
            {"id": "mem_7", "kind": "KIND_AGENT", "handle": "loupe", "name": "Loupe"},
            {"id": "mem_9", "kind": "KIND_AGENT", "handle": "cairn", "name": "Cairn"},
        ]}})
    }

    /// The view drawn on a 100 × 30 terminal, a line each.
    fn drawn(v: &View) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
        t.draw(|f| v.draw(f)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
            .collect()
    }

    fn has(lines: &[String], what: &str) -> bool {
        lines.iter().any(|l| l.contains(what))
    }

    #[test]
    fn machines_show_from_what_the_node_reads() {
        let mut v = view();
        v.took(Ok(nodes()), "14:03");
        let lines = drawn(&v);
        assert!(lines[0].contains("Pointman · on mac-m4") && lines[0].contains("2 machines · 1 up"), "{}", lines[0]);
        for name in ["Overview", "Agents", "Chat", "Runs", "Needs you", "Projects", "Activity", "Machines"] {
            assert!(lines[1].contains(name), "{name} in {}", lines[1]);
        }
        assert!(has(&lines, "● mac-m4") && has(&lines, "○ jamess-macbook-air"));
        assert!(has(&lines, "@loupe") && has(&lines, "working"), "agents' sessions on the overview");
        assert!(lines[29].contains("tab/⇧tab screens") && lines[29].contains("updated 14:03"), "{}", lines[29]);

        v.key(key(KeyCode::BackTab));
        let lines = drawn(&v);
        assert!(has(&lines, "online, on the stream · Pointman 0.1.0 · darwin") && has(&lines, "212 GB"));
        let failed = lines.iter().position(|l| l.contains("failed: opendesign 0.1.1")).unwrap();
        assert!(lines[failed + 1].contains("running: rota 0.13.1"), "failed ones first");
        assert!(has(&lines, "@loupe working since") && has(&lines, "· 2.1 GB"));
        assert!(has(&lines, "a1b2c3d4 · 480 MB"), "a session that isn't an agent's, under others");
        v.key(key(KeyCode::Char('j')));
        let lines = drawn(&v);
        assert!(has(&lines, "last seen") && has(&lines, "○ jamess-macbook-air   seen"), "the second machine, picked");
        v.key(key(KeyCode::Char('j')));
        assert!(has(&drawn(&v), "last seen"), "j stops at the last");
    }

    #[test]
    fn agents_list_working_ones_first() {
        let mut v = view();
        v.took(Ok(nodes()), "14:03");
        v.key(key(KeyCode::Tab));
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap();
        assert!(at("@loupe") < at("@cairn"));
        assert!(has(&lines, "Uses 2.1 GB."), "the picked agent's memory");
    }

    #[test]
    fn screens_that_need_more_say_what_they_wait_on() {
        let mut v = view();
        v.took(Ok(nodes()), "14:03");
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        assert_eq!(v.screen(), Screen::Runs);
        assert!(has(&drawn(&v), "PT-3"));
        v.key(key(KeyCode::Tab));
        assert!(has(&drawn(&v), "asks your phone once"));
    }

    #[test]
    fn a_failed_ask_keeps_the_machines_and_says_why() {
        let mut v = view();
        v.took(Ok(nodes()), "14:03");
        v.took(Err("core didn't answer\nmore".into()), "14:04");
        let lines = drawn(&v);
        assert!(has(&lines, "● mac-m4"));
        assert!(lines[29].contains("core didn't answer") && !lines[29].contains("more"), "{}", lines[29]);
    }

    /// `session.list`'s answer: one agent's, and one whose agent the node doesn't know.
    fn local() -> Value {
        json!({"id": 1, "ok": true, "sessions": [
            {"agent": {"id": "mem_9", "name": "cairn"}, "pane": "cairn-k2", "state": "idle", "since": 1793170000.0},
            {"pane": "w2V-p1", "state": "idle"},
            {"agent": {"id": "mem_7", "name": "loupe"}, "pane": "loupe-mvr8", "state": "working", "since": 1793171000.0},
        ]})
    }

    #[test]
    fn chat_lists_this_machines_sessions_and_enter_opens_the_picked_one() {
        let mut v = view();
        // core away: the machines can't be asked, and Chat still has the node's sessions
        v.took(Err("core didn't answer".into()), "14:04");
        v.took_local(Ok(local()));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        assert_eq!(v.screen(), Screen::Chat);
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        assert!(at("@loupe") < at("@cairn") && at("@cairn") < at("w2V-p1"), "working first, nameless last");
        assert!(has(&lines, "Agents on mac-m4") && has(&lines, "Enter opens @loupe's session here"));
        assert!(lines[29].contains("enter open"), "{}", lines[29]);
        assert_eq!(v.take_open(), None);
        v.key(key(KeyCode::Enter));
        assert_eq!(v.take_open(), Some(("loupe-mvr8".to_string(), "@loupe".to_string())));
        assert_eq!(v.take_open(), None, "once");
        v.key(key(KeyCode::Char('j')));
        v.key(key(KeyCode::Char('j')));
        v.key(key(KeyCode::Enter));
        assert_eq!(v.take_open(), Some(("w2V-p1".to_string(), "w2V-p1".to_string())), "by its pane");
        // Enter opens nothing on the other screens
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Enter));
        assert_eq!(v.take_open(), None);
    }

    #[test]
    fn chat_says_when_the_node_cant_be_asked() {
        let mut v = view();
        v.took_local(Ok(local()));
        v.took_local(Err("this machine's node isn't running (nothing on /x/node.sock)".into()));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        let lines = drawn(&v);
        assert!(has(&lines, "@loupe"), "the sessions from before");
        assert!(has(&lines, "node isn't running"));
        let mut v = view();
        v.took_local(Ok(json!({"ok": true, "sessions": []})));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        assert!(has(&drawn(&v), "No agent is on this machine."));
    }

    #[test]
    fn the_pick_stays_on_its_session_as_the_list_is_sorted_again() {
        let mut v = view();
        v.took_local(Ok(local()));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Char('j')));
        // @cairn starts working: it goes first, and the pick goes with it
        let mut now = local();
        now["sessions"][0]["state"] = json!("working");
        now["sessions"][2]["state"] = json!("idle");
        v.took_local(Ok(now));
        v.key(key(KeyCode::Enter));
        assert_eq!(v.take_open(), Some(("cairn-k2".to_string(), "@cairn".to_string())));
    }

    /// A view on mac-m4 at 10:40 UTC on 30 Oct, as the board's times in [`board`] are.
    fn view() -> View {
        let mut v = View::new("mac-m4");
        v.clock = || epoch("2026-10-30T10:40:00Z").unwrap_or(0);
        v
    }

    /// [`follow`]'s answer: [`nodes`], with every agent in the registry and what core says each is up to.
    /// @macnet and @editor are woken on a mention and have no session: @macnet is in a run, @editor's ended.
    /// @agentgone was last active three weeks ago, and @archive was despawned: nothing wakes it.
    fn board() -> Value {
        let mut b = nodes();
        let on = |m: &str| json!({"id": "machine_1", "name": m});
        b["agents"] = json!([
            {"id": "mem_7", "handle": "loupe", "machine": on("mac-m4"), "resident": true, "wakes": true},
            {"id": "mem_9", "handle": "cairn", "machine": on("mac-m4"), "resident": true, "wakes": true},
            {"id": "mem_11", "handle": "macnet", "machine": on("mac-m4"), "wakes": true},
            {"id": "mem_12", "handle": "editor", "machine": on("mac-m4"), "wakes": true},
            {"id": "mem_13", "handle": "airsetup", "machine": on("jamess-macbook-air"), "wakes": true},
            {"id": "mem_14", "handle": "archive", "machine": on("mac-m4")},
            {"id": "mem_15", "handle": "agentgone", "machine": on("mac-m4"), "wakes": true},
        ]);
        let seen = |h: &str, status: &str, at: &str| json!({"member": {"id": "mem_1", "name": h}, "status": status, "registered": true, "lastActiveAt": at});
        b["available"] = json!([
            seen("loupe", "STATUS_LIVE", "2026-10-30T10:37:00Z"),
            seen("macnet", "STATUS_WORKING", "2026-10-30T10:38:00Z"),
            seen("editor", "STATUS_WAKES", "2026-10-30T09:12:00Z"),
            seen("airsetup", "STATUS_WAKES", "2026-10-29T16:00:00Z"),
            seen("agentgone", "STATUS_WAKES", "2026-10-09T08:00:00Z"),
            {"member": {"id": "mem_2", "name": "james"}, "status": "STATUS_LIVE"},
        ]);
        b["available"][1]["activity"] = json!("Building the Mac app\nstep 3");
        b
    }

    /// PT-13 (James, 30 Oct: "only you and loupe are present there but there should be many other agents"): every
    /// agent in the registry, on its machine, with what it's doing, not only those with a session.
    #[test]
    fn agents_list_every_registered_agent_and_what_each_is_doing() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        assert!(has(&drawn(&v), "Agents · 2 of 5 running · +1 quiet"), "the overview's box");
        v.key(key(KeyCode::Tab));
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        // at work first (a session's or a run), then open sessions, then those a mention wakes
        assert!(at("@loupe") < at("@macnet") && at("@macnet") < at("@cairn"));
        assert!(at("@cairn") < at("@airsetup") && at("@airsetup") < at("@editor"));
        assert!(!has(&lines, "@james"), "people aren't agents");
        // the list's half of the line: its handle, then the word
        let word = |h: &str| {
            lines[at(h)].chars().take(45).collect::<String>().split_whitespace().nth(1).unwrap_or("").to_string()
        };
        assert_eq!(
            ["@loupe", "@macnet", "@cairn", "@airsetup", "@editor"].map(word),
            ["working", "running", "idle", "wakes", "wakes"]
        );
        // the wake-on-mention agent mid-run: where, and what on
        v.key(key(KeyCode::Char('j')));
        let lines = drawn(&v);
        assert!(has(&lines, "Running on mac-m4, in a run"), "{lines:#?}");
        assert!(has(&lines, "Now: Building the Mac app") && !has(&lines, "step 3"), "{lines:#?}");
        // and the idle one: a mention wakes it, and when it was last active
        for _ in 0..3 {
            v.key(key(KeyCode::Char('j')));
        }
        let lines = drawn(&v);
        assert!(has(&lines, "Wakes on a mention on mac-m4") && has(&lines, "Last active "), "{lines:#?}");
    }

    /// Shipwright's review ([28142]: "James asked for the agents that are here"): despawned agents are left out, and
    /// those not active in a week fold into one line till `a` shows them, the pick staying on its agent.
    #[test]
    fn despawned_agents_are_left_out_and_quiet_ones_fold_till_a_shows_them() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        v.key(key(KeyCode::Tab));
        let lines = drawn(&v);
        assert!(!has(&lines, "@archive") && !has(&lines, "@agentgone"), "{lines:#?}");
        assert!(has(&lines, "+1 quiet · a shows all"), "{lines:#?}");
        // the fold line isn't one to pick: j stops at the last agent
        for _ in 0..9 {
            v.key(key(KeyCode::Char('j')));
        }
        assert_eq!(v.rows()[v.picked].handle, "editor");
        v.key(key(KeyCode::Char('a')));
        let lines = drawn(&v);
        assert!(has(&lines, "@agentgone") && has(&lines, "1 quiet shown · a folds them"), "{lines:#?}");
        assert!(!has(&lines, "@archive"), "despawned stays out, all or not");
        assert_eq!(v.rows()[v.picked].handle, "editor", "the pick stays on its agent");
        // @agentgone, @airsetup, @editor: back two to it
        v.key(key(KeyCode::Char('k')));
        v.key(key(KeyCode::Char('k')));
        assert!(has(&drawn(&v), "Last active 9 Oct."), "{:#?}", drawn(&v));
        v.key(key(KeyCode::Char('a')));
        assert!(!has(&drawn(&v), "@agentgone"));
        // never active is quiet too; an agent at work or in a session never is
        let mut b = board();
        b["available"].as_array_mut().unwrap().retain(|a| a["member"]["name"] != "agentgone");
        b["available"][0]["lastActiveAt"] = json!("2026-10-01T10:00:00Z");
        v.took(Ok(b), "10:39");
        let lines = drawn(&v);
        assert!(has(&lines, "@loupe") && !has(&lines, "@agentgone") && has(&lines, "+1 quiet"), "{lines:#?}");
    }

    /// Shipwright's review ([28142]): ListAvailable takes core 4–5 s, so it's asked only while a screen shows the
    /// agents, and at most every 30 s, answered or not.
    #[test]
    fn core_is_asked_about_the_agents_only_while_they_show_and_seldom() {
        let mut v = view();
        let shows: Vec<bool> = SCREENS
            .iter()
            .map(|_| {
                let s = v.shows_agents();
                v.key(key(KeyCode::Tab));
                s
            })
            .collect();
        assert_eq!(shows, [true, true, true, false, false, false, false, false]);
        let (mut slow, mut asked) = (Slow::default(), 0);
        for _ in 0..3 {
            slow.ask(SEEN_EVERY, || {
                asked += 1;
                Ok(vec![json!(1)])
            });
        }
        assert_eq!((asked, slow.got.len()), (1, 1), "once in 30 s");
        slow.ask(Duration::ZERO, || anyhow::bail!("core is slow"));
        slow.ask(SEEN_EVERY, || anyhow::bail!("asked too soon"));
        assert_eq!((slow.got.len(), slow.failed.as_deref()), (1, Some("core is slow")), "a failure keeps what it had");
        slow.ask(Duration::ZERO, || Ok(vec![]));
        assert_eq!((slow.got.len(), slow.failed), (0, None));
    }

    #[test]
    fn the_agents_pick_stays_on_its_agent_as_the_list_is_sorted_again() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        v.key(key(KeyCode::Tab));
        for _ in 0..4 {
            v.key(key(KeyCode::Char('j')));
        }
        assert_eq!(v.rows()[v.picked].handle, "editor");
        // @editor is woken: it goes up with the ones at work, and the pick goes with it; @macnet's run is over
        let mut now = board();
        now["available"][1]["status"] = json!("STATUS_WAKES");
        now["available"][2]["status"] = json!("STATUS_WORKING");
        v.took(Ok(now), "10:40");
        let (picked, rows) = (v.picked, v.rows());
        assert_eq!((rows[picked].handle.as_str(), rows[picked].doing), ("editor", Doing::Running));
        assert_eq!(rows.iter().find(|r| r.handle == "macnet").unwrap().doing, Doing::Wakes);
    }

    #[test]
    fn an_agent_out_of_usage_says_so() {
        let mut b = board();
        b["available"][2]["outOfUsage"] = json!(true);
        let mut v = view();
        v.took(Ok(b), "10:38");
        let rows = v.rows();
        let editor = rows.iter().find(|r| r.handle == "editor").unwrap();
        assert!(
            editor.about(now()).join(" ").contains("out of usage: a mention gets no answer"),
            "{:?}",
            editor.about(now())
        );
    }

    /// PT-13: Chat lists this machine's agents with no session too, after the sessions, and says plainly there's
    /// nothing to open for them.
    #[test]
    fn chat_says_which_agents_have_a_session_to_open() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        v.took_local(Ok(local()));
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        assert!(at("w2V-p1") < at("@macnet") && at("@macnet") < at("@editor") && at("@editor") < at("+1 quiet"));
        assert!(!has(&lines, "@airsetup"), "the Air's agents are the Air's");
        assert!(!has(&lines, "@archive") && !has(&lines, "@agentgone"), "{lines:#?}");
        assert!(lines[at("@macnet")].contains("running") && lines[at("@macnet")].contains("no session"));
        assert!(lines[at("@editor")].contains("wakes") && lines[at("@editor")].contains("no session"));
        // past the three sessions: @macnet, in a run
        for _ in 0..3 {
            v.key(key(KeyCode::Char('j')));
        }
        assert!(has(&drawn(&v), "No session to open: a run has nothing to type into."));
        v.key(key(KeyCode::Enter));
        assert_eq!(v.take_open(), None, "nothing to open");
        v.key(key(KeyCode::Char('j')));
        let lines = drawn(&v);
        assert!(has(&lines, "No session to open. Mention @editor"), "{lines:#?}");
        // the node's sessions come and go: the pick stays on @editor
        let mut fewer = local();
        fewer["sessions"].as_array_mut().unwrap().remove(1);
        v.took_local(Ok(fewer));
        assert!(matches!(v.talks().get(v.picked), Some(Talk::Without(r)) if r.handle == "editor"));
    }

    #[test]
    fn agents_that_cant_be_read_keep_those_from_before_and_the_machines_still_show() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        let mut later = nodes();
        later["unread"] = json!("the agents: server: forbidden");
        v.took(Ok(later), "10:39");
        let lines = drawn(&v);
        assert!(has(&lines, "● mac-m4") && has(&lines, "@macnet"), "{lines:#?}");
        assert!(lines[29].contains("the agents: server: forbidden"), "{}", lines[29]);
    }

    #[test]
    fn times_read_as_today_or_their_day() {
        let t = epoch("2026-10-28T12:00:00Z").unwrap();
        assert_eq!(day_or_time(t, t + 60), hhmm(t));
        let then = day_or_time(t, t + 3 * 86_400);
        assert!(then.ends_with(" Oct") && !then.contains(':'), "{then}");
    }

    /// A node slower than the read timeout to answer `session.keys` gets them once, never again (pm-cli's review,
    /// thread 4555 [25757]: on fa96129b it got Enter twice).
    #[test]
    fn a_slow_node_gets_keys_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = std::path::PathBuf::from("/tmp").join(format!("pmk{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let seen = std::sync::Arc::new(AtomicUsize::new(0));
        let count = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { return };
                let count = count.clone();
                std::thread::spawn(move || {
                    let mut w = conn.try_clone().unwrap();
                    for line in BufReader::new(conn).lines() {
                        if line.is_err() {
                            return;
                        }
                        count.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_secs(11));
                        let _ = writeln!(w, "{}", json!({"id": 1, "ok": true, "state": "working"}));
                    }
                });
            }
        });
        let mut node = NodeLine::new(&path);
        let got = node.ask(json!({"op": "session.keys", "pane": "p", "keys": "\r"}));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen.load(Ordering::SeqCst), 1, "Enter typed once; ask gave {got:?}");
        assert_eq!(got.unwrap_err(), "this machine's node didn't answer within 10 s");
    }

    #[test]
    fn a_paste_keeps_its_brackets_only_for_a_program_that_takes_them() {
        let pasted = "\x1b[200~one\ntwo\x1b[201~".to_string();
        assert_eq!(for_session(pasted.clone(), true), pasted);
        assert_eq!(for_session(pasted, false), "one\ntwo");
        assert_eq!(for_session("plain\r".into(), false), "plain\r");
    }

    #[test]
    fn the_hint_says_when_the_session_is_cut_to_fit() {
        let fits = hint_for("@loupe", (120, 40), (130, 45));
        assert!(fits.contains("Ctrl-] then . goes back") && !fits.contains("cut to fit"), "{fits}");
        let cut = hint_for("@loupe", (120, 40), (80, 24));
        assert!(cut.contains("session 120×40, terminal 80×24: cut to fit"), "{cut}");
    }

    #[test]
    fn a_short_terminal_shows_a_sessions_bottom_rows() {
        let rows: Vec<String> = (1..=40).map(|i| format!("row {i}")).collect();
        assert_eq!(window(rows.clone(), 50).len(), 40);
        let w = window(rows, 24);
        assert_eq!((w.len(), w[0].as_str(), w[23].as_str()), (24, "row 17", "row 40"));
    }

    #[test]
    fn question_mark_shows_the_keys_and_esc_closes_them() {
        let mut v = view();
        v.key(key(KeyCode::Char('?')));
        assert!(has(&drawn(&v), "Next or previous screen"));
        v.key(key(KeyCode::Esc));
        assert!(!has(&drawn(&v), "Next or previous screen"));
    }
}
