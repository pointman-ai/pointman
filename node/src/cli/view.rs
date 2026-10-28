//! The view plain `pm` opens on a terminal (PT-4, epic PT-1; James, thread 2800 [16800]: "a gods eye view
//! of my pointman network and activity"), as its page shapes it:
//! https://spacesheep.dev/@james/mb-545-your-whole-pointman-live-in-one-terminal
//!
//! This is its frame: seven screens, Tab and Shift+Tab between them (James, [16848]: digits stay free to answer
//! decisions), and what this machine's node may read today: the network's machines, their extensions, their
//! agents' sessions and memory (GET …/nodes). Runs, Needs you, projects and activity come once core lets a node
//! read what an agent reads (PT-3, PT-6; James, [16875]).

use std::ffi::{OsStr, OsString};
use std::io::IsTerminal;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap};
use ratatui::Frame;
use serde_json::{json, Value};

use super::admin::{hhmm, local_hhmm};
use super::api;

/// Set in every agent's session and run (sessions.rs, runs.rs): an agent's plain `pm` prints help, even in a
/// terminal of its own, as some clients' shell tools are (cairn, thread 2800 [16840]).
pub const OFF: (&str, &str) = ("POINTMAN_VIEW", "off");

/// Free disk under this shows red: builds and renders start failing (thread 1018, 19 Oct).
const LOW_DISK_GB: f64 = 20.0;

/// How often the machines are asked for again.
const EVERY: Duration = Duration::from_secs(5);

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
    Runs,
    Needs,
    Projects,
    Activity,
    Machines,
}

const SCREENS: [Screen; 7] = [
    Screen::Overview,
    Screen::Agents,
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
        }
    }

    /// What the last ask for the machines got (ListNodes' answer), at `at` (HH:MM). A failed ask keeps the machines
    /// from before.
    pub fn took(&mut self, got: Result<Value, String>, at: &str) {
        match got {
            Ok(answer) => {
                self.machines = list(&answer["nodes"]).iter().map(|n| Machine::from(n, &answer["linked"])).collect();
                self.news = Ok(format!("updated {at}"));
            }
            Err(e) => self.news = Err(e),
        }
        self.picked = self.picked.min(self.lines().saturating_sub(1));
    }

    #[cfg(test)]
    fn screen(&self) -> Screen {
        self.screen
    }

    /// Every agent's session, with its machine, working ones first.
    fn sessions(&self) -> Vec<(&Machine, &Session)> {
        let mut all: Vec<(&Machine, &Session)> =
            self.machines.iter().flat_map(|m| m.sessions.iter().map(move |s| (m, s))).collect();
        all.sort_by_key(|(_, s)| (s.state != "working", s.handle.clone()));
        all
    }

    /// How many lines the screen's list has.
    fn lines(&self) -> usize {
        match self.screen {
            Screen::Machines => self.machines.len(),
            Screen::Agents => self.sessions().len(),
            _ => 0,
        }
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
        let hint = Line::from(" tab/⇧tab screens  j/k move  ? keys  q quit").style(Style::new().fg(Color::Gray));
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
        let lines: Vec<Line> = self.sessions().iter().map(|(m, s)| session_line(m, s)).collect();
        f.render_widget(Paragraph::new(lines).block(boxed("Agents")), agents);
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
        let all = self.sessions();
        let items: Vec<ListItem> = all.iter().map(|(m, s)| ListItem::new(session_line(m, s))).collect();
        picked_list(f, left, "Agents", items, self.picked);
        let mut lines = vec![];
        if let Some((m, s)) = all.get(self.picked) {
            lines.push(Line::from(Span::styled(format!("@{}", s.handle), Style::new().add_modifier(Modifier::BOLD))));
            lines.push(Line::from(format!("{} since {}", s.state, local_hhmm(s.since.as_deref()))));
            lines.push(Line::from(format!("on {}", m.name)));
            if let Some(mb) = m.memory_of(&s.handle) {
                lines.push(Line::from(format!("uses {}", memory(mb))));
            }
            lines.push(Line::from(""));
            lines.push(Line::from("Its live steps come with its runs (PT-6).").style(Style::new().fg(Color::DarkGray)));
        } else {
            lines.push(Line::from("No agent has a session open.").style(Style::new().fg(Color::DarkGray)));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed("")), right);
    }

    fn machines(&self, f: &mut Frame, area: Rect) {
        let [left, right] = Layout::horizontal([Constraint::Percentage(38), Constraint::Percentage(62)]).areas(area);
        let items: Vec<ListItem> = self.machines.iter().map(|m| ListItem::new(machine_name(m))).collect();
        picked_list(f, left, "Machines", items, self.picked);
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

fn picked_list(f: &mut Frame, area: Rect, title: &str, items: Vec<ListItem>, picked: usize) {
    let mut state = ListState::default().with_selected((!items.is_empty()).then_some(picked));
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

/// @handle state since HH:MM, on its machine.
fn session_line(m: &Machine, s: &Session) -> Line<'static> {
    let style = match s.state.as_str() {
        "working" => Style::new().fg(Color::Yellow),
        "asking" | "waiting" => Style::new().fg(Color::Magenta),
        _ => Style::new().fg(Color::Gray),
    };
    Line::from(vec![
        Span::raw(format!("@{:<14} ", s.handle)),
        Span::styled(format!("{:<8}", s.state), style),
        Span::raw(format!(" {}  {}", local_hhmm(s.since.as_deref()), m.name)),
    ])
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

/// Asks for the machines every few seconds, as this machine's node, while the view is open.
fn follow(tx: mpsc::Sender<Result<Value, String>>) {
    let mut ws: Option<String> = None;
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
            super::typed::call(&core, "NodeService.ListNodes", req)
        })();
        if tx.send(got.map_err(|e| format!("{e:#}"))).is_err() {
            return;
        }
        std::thread::sleep(EVERY);
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The view, till its person quits: the terminal as it was afterwards, whatever happened.
pub fn run() -> Result<()> {
    let here = super::board().map(|b| b.name).unwrap_or_else(|_| crate::config::short_hostname().unwrap_or_default());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || follow(tx));
    let mut term = ratatui::try_init()?;
    let mut view = View::new(&here);
    let ran = (|| -> Result<()> {
        loop {
            while let Ok(got) = rx.try_recv() {
                view.took(got, &hhmm(now()));
            }
            term.draw(|f| view.draw(f))?;
            if event::poll(Duration::from_millis(200))? {
                if let Event::Key(k) = event::read()? {
                    if !view.key(k) {
                        return Ok(());
                    }
                }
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
        let mut v = View::new("mac-m4");
        v.took(Ok(nodes()), "14:03");
        let lines = drawn(&v);
        assert!(lines[0].contains("Pointman · on mac-m4") && lines[0].contains("2 machines · 1 up"), "{}", lines[0]);
        for name in ["Overview", "Agents", "Runs", "Needs you", "Projects", "Activity", "Machines"] {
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
        let mut v = View::new("mac-m4");
        v.took(Ok(nodes()), "14:03");
        v.key(key(KeyCode::Tab));
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap();
        assert!(at("@loupe") < at("@cairn"));
        assert!(has(&lines, "uses 2.1 GB"), "the picked agent's memory");
    }

    #[test]
    fn screens_that_need_more_say_what_they_wait_on() {
        let mut v = View::new("mac-m4");
        v.took(Ok(nodes()), "14:03");
        v.key(key(KeyCode::Tab));
        v.key(key(KeyCode::Tab));
        assert_eq!(v.screen(), Screen::Runs);
        assert!(has(&drawn(&v), "PT-3"));
        v.key(key(KeyCode::Tab));
        assert!(has(&drawn(&v), "asks your phone once"));
    }

    #[test]
    fn a_failed_ask_keeps_the_machines_and_says_why() {
        let mut v = View::new("mac-m4");
        v.took(Ok(nodes()), "14:03");
        v.took(Err("core didn't answer\nmore".into()), "14:04");
        let lines = drawn(&v);
        assert!(has(&lines, "● mac-m4"));
        assert!(lines[29].contains("core didn't answer") && !lines[29].contains("more"), "{}", lines[29]);
    }

    #[test]
    fn question_mark_shows_the_keys_and_esc_closes_them() {
        let mut v = View::new("mac-m4");
        v.key(key(KeyCode::Char('?')));
        assert!(has(&drawn(&v), "Next or previous screen"));
        v.key(key(KeyCode::Esc));
        assert!(!has(&drawn(&v), "Next or previous screen"));
    }
}
