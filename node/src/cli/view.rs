//! The view plain `pm` opens on a terminal (PT-4, epic PT-1; James, thread 2800 [16800]: "a gods eye view
//! of my pointman network and activity"), as its page shapes it:
//! https://spacesheep.dev/@james/mb-545-your-whole-pointman-live-in-one-terminal
//!
//! This is its frame: eight screens, Tab and Shift+Tab between them (James, [16848]: digits stay free to answer
//! decisions), and what this machine's node reads as an agent does (PT-3): the network's machines, their extensions,
//! their agents' sessions and memory (GET …/nodes); runs, what happened and the projects' open work (PT-6; James,
//! thread 4555 [28188]: "if the tui can be opened that machine should have all the permission it needs to show
//! everything"). Each is asked only while a screen shows it.
//!
//! What's yours, your Needs you and what happened (your DMs too), the node reads as this machine's owner, with no card
//! on your phone (James, [28663]: "Machine reads them, no card"): core answers those reads as you when the node's
//! token asks with `Pointman-Reads-As: owner` (api::OWNER_READS), and refuses it anywhere else. Any agent on this
//! machine could read them too, as it runs the same `pm`: James's call ([28200]).
//!
//! Chat (PT-12; James, thread 4555 [25669], [25677]) is for when the board can't be reached: this machine's agents'
//! sessions, from the node's own socket, and Enter opens one live, its terminal drawn here and your keys typed into
//! it, with no core in the path. Anyone with the view open may (James, [25674]: "TUI is a last resort and should
//! be permissive").
//!
//! Agents and Chat list every agent in the registry, not only those with a session (PT-13): most are woken on a
//! mention for a run that ends with its turn, so a node's sessions are only its resident agents'. Despawned ones are
//! left out, and those not active in a week fold into one line till `a` shows them (shipwright's review, [28142]).

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap};
use ratatui::Frame;
use regex::Regex;
use serde_json::{json, Value};

use super::admin::{epoch, hhmm, local_hhmm};
use super::api;

use crate::ipc::blocking::UnixStream;

/// Set in every agent's session and run (sessions.rs, runs.rs): an agent's plain `pm` prints help, even in a
/// terminal of its own, as some harnesses' shell tools are (cairn, thread 2800 [16840]).
pub const OFF: (&str, &str) = ("POINTMAN_VIEW", "off");

/// Free disk under this shows red: builds and renders start failing (thread 1018, 19 Oct).
const LOW_DISK_GB: f64 = 20.0;

/// Under this many columns a list goes above its details, not beside them.
const NARROW: u16 = 70;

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

/// How far back Activity starts: this many events before now, about a quarter of an hour on a busy day (30 Oct).
const REWIND: u64 = 5_000;

/// The most lines Activity keeps.
const KEEP: usize = 300;

/// Kinds Activity leaves out (ListEvents' `skip`): who's reading, present, joining or leaving, statuses and edits as
/// they stream, runs, which Runs shows, and what's only yours as it changes: what waits on you (the Needs feed's own
/// signal, a bare "needs you changed" on Activity, PT-17), your groups, layout, panes, settings, themes and devices,
/// and live traces.
const NOISE: [&str; 22] = [
    "work_updated",
    "run_updated",
    "channel_read",
    "thread_read",
    "channel_present",
    "channel_status",
    "channel_members",
    "today_updated",
    "thread_updated",
    "follow_updated",
    "group_updated",
    "node_updated",
    "job_updated",
    "reaction_changed",
    "post_edited",
    "needs_you_changed",
    "layout_updated",
    "pane_controlled",
    "config_updated",
    "themes_updated",
    "device_updated",
    "run_events",
];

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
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

    /// Whether it shows the agents, so [`follow`] asks core what they're up to (shipwright's review, [28142]).
    fn shows_agents(self) -> bool {
        matches!(self, Screen::Overview | Screen::Agents | Screen::Chat)
    }
}

/// What the board's screens read besides the machines and the agents (PT-6): each asked only while a screen shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    Runs,
    Needs,
    Activity,
    Projects,
}

impl Feed {
    const ALL: [Feed; 4] = [Feed::Runs, Feed::Needs, Feed::Activity, Feed::Projects];

    /// Whether `screen` shows it: Overview has a box of what needs you, one of runs and one of what happened; Agents
    /// and Chat say when a running agent's run began (cairn, thread 4555 [28759]).
    fn on(self, screen: Screen) -> bool {
        match self {
            Feed::Runs => matches!(screen, Screen::Overview | Screen::Agents | Screen::Chat | Screen::Runs),
            Feed::Needs => matches!(screen, Screen::Overview | Screen::Needs),
            Feed::Activity => matches!(screen, Screen::Overview | Screen::Activity),
            Feed::Projects => screen == Screen::Projects,
        }
    }

    /// How often it's asked again while it shows: runs as the agents are (30 s, [28142]); what needs you a little
    /// sooner; what happened from a cursor, whose next page is cheap; the projects' open work seldom.
    fn every(self) -> Duration {
        Duration::from_secs(match self {
            Feed::Runs => 30,
            Feed::Needs => 15,
            Feed::Activity => 10,
            Feed::Projects => 60,
        })
    }
}

/// A run, as ListRuns says it is, with its channel's name and the words of the post that woke it from the answer's
/// `linked`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Run {
    pub id: String,
    pub agent: String,
    /// running, stopping, done, failed or stopped
    pub state: String,
    /// Where it is: its channel's name in quotes (names repeat), or a DM.
    pub channel: String,
    pub started: Option<String>,
    pub finished: Option<String>,
    pub activity: String,
    pub summary: String,
    pub error: String,
    pub steps: Option<i64>,
    pub cost: Option<f64>,
    /// The project item it's on: its ref.
    pub item: String,
    pub woke_by: String,
}

impl Run {
    pub fn from(r: &Value, linked: &Value) -> Run {
        let find = |kind: &str, id: &Value| list(&linked[kind]).iter().find(|x| x["id"] == *id).cloned();
        let state = match r["state"].as_str() {
            Some("STATE_RUNNING") => "running",
            Some("STATE_CANCELLING") => "stopping",
            Some("STATE_DONE") => "done",
            Some("STATE_FAILED") => "failed",
            Some("STATE_CANCELLED") => "stopped",
            _ => "?",
        };
        Run {
            id: text(&r["id"]),
            agent: text(&r["agent"]["name"]),
            state: state.into(),
            channel: channel_name(&r["channel"], linked),
            started: r["startedAt"].as_str().map(str::to_string),
            finished: r["finishedAt"].as_str().map(str::to_string),
            activity: one_line(&text(&r["activity"])),
            summary: text(&r["summary"]),
            error: text(&r["error"]),
            steps: r["steps"].as_i64(),
            cost: r["costUsd"].as_f64(),
            item: text(&r["item"]["item"]["name"]),
            woke_by: find("posts", &r["trigger"]["id"]).map(|p| one_line(&text(&p["preview"]))).unwrap_or_default(),
        }
    }

    fn running(&self) -> bool {
        matches!(self.state.as_str(), "running" | "stopping")
    }

    /// “its channel's name”, or a DM
    fn place(&self) -> String {
        self.channel.clone()
    }
}

/// Something waiting on you, as Needs you lists it: a decision, question or request for you, a run your post woke
/// that's stuck or lost its node, or a record an agent or a workflow raised for you (blocked, failed, or done and not
/// seen yet).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Need {
    pub id: String,
    pub at: Option<String>,
    /// decision, question, request, stuck, offline; blocked, failed, done, working
    pub kind: String,
    /// Who and where.
    pub what: String,
    /// Its words in a line, and whole.
    pub words: String,
    pub full: String,
}

impl Need {
    /// One of ListNeedsYou's items: who asked and where, from the answer's `linked`.
    pub fn from_item(i: &Value, linked: &Value) -> Need {
        let post = &i["post"];
        let kind = match i["kind"].as_str() {
            Some("KIND_DECISION") => "decision",
            Some("KIND_QUESTION") => "question",
            Some("KIND_REQUEST") => "request",
            Some("KIND_STUCK") => "stuck",
            Some("KIND_OFFLINE") => "offline",
            _ => "?",
        };
        let full: Vec<&str> = list(&post["blocks"]).iter().filter_map(|b| b["text"]["markdown"].as_str()).collect();
        Need {
            id: text(&post["id"]),
            at: post["createdAt"].as_str().map(str::to_string),
            kind: kind.into(),
            what: format!("@{}{}", text(&post["author"]["name"]), where_in(&post["channel"], linked)),
            words: said(full.first().copied().unwrap_or("")),
            full: full.join("\n\n"),
        }
    }

    /// One of ListNeedRecords' records: the agent it's about (or the program that raised it) and its title.
    pub fn from_record(r: &Value, linked: &Value) -> Need {
        let kind = match r["state"].as_str() {
            Some("STATE_BLOCKED") => "blocked",
            Some("STATE_ERROR") => "failed",
            Some("STATE_DONE") => "done",
            Some("STATE_WORKING") => "working",
            _ => "?",
        };
        let agent = r["agent"]["name"].as_str().map(str::to_string).or_else(|| {
            list(&linked["members"]).iter().find(|m| m["id"] == r["agent"]["id"]).map(|m| text(&m["name"]))
        });
        let who = agent.filter(|a| !a.is_empty()).map(|a| format!("@{a}")).or(r["app"].as_str().map(str::to_string));
        let what: Vec<String> = who.into_iter().chain([text(&r["title"])]).filter(|w| !w.is_empty()).collect();
        Need {
            id: format!("record {}", text(&r["id"])),
            at: r["updatedAt"].as_str().map(str::to_string),
            kind: kind.into(),
            what: what.join(" "),
            words: one_line(&text(&r["msg"])),
            full: text(&r["msg"]),
        }
    }
}

/// A channel as a place, from an answer's `linked`: “its name” in quotes, since names repeat, or "a DM", which its
/// members name; "" for one the answer doesn't name. Core's refs carry only the channel's id: its name and kind are
/// its summary's.
fn channel_name(channel: &Value, linked: &Value) -> String {
    let listed = list(&linked["channels"]).iter().find(|c| !channel["id"].is_null() && c["id"] == channel["id"]);
    let c = listed.unwrap_or(channel);
    if c["kind"] == "KIND_DM" {
        return "a DM".into();
    }
    match c["name"].as_str().map(|n| n.split_whitespace().collect::<Vec<_>>().join(" ")) {
        Some(n) if !n.is_empty() => format!("“{n}”"),
        _ => String::new(),
    }
}

/// Where a post is, as " in “its channel”" or " in a DM" ([`channel_name`]); "" for nowhere the answer names.
fn where_in(channel: &Value, linked: &Value) -> String {
    match channel_name(channel, linked) {
        place if place.is_empty() => place,
        place => format!(" in {place}"),
    }
}

/// A channel as Activity's column has it (EXT-283): #its name, or DM.
fn channel_tag(channel: &Value, linked: &Value) -> String {
    match channel_name(channel, linked).trim_matches(['“', '”']) {
        "" => String::new(),
        "a DM" => "DM".into(),
        name => format!("#{name}"),
    }
}

/// Something that happened, as a line of Activity, in columns (EXT-283): when, where, who, and what they did or said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Happened {
    pub id: String,
    pub at: Option<String>,
    /// #its channel, DM, or the task or project it's about
    pub place: String,
    /// @who did it
    pub who: String,
    /// What was done; "" for a post's own words
    pub what: String,
    pub words: String,
    /// A post's link, for the app (EXT-285); "" for anything else
    pub link: String,
}

impl Happened {
    /// One of ListEvents' events, its channel's name from the answer's `linked`; one that names nothing is left out.
    pub fn from(e: &Value, linked: &Value) -> Option<Happened> {
        let place = channel_tag(&e["channel"], linked);
        let kind = e.as_object().and_then(|o| {
            o.keys().find(|k| !matches!(k.as_str(), "id" | "time" | "workspace" | "channel" | "inThread")).cloned()
        })?;
        let payload = &e[kind.as_str()];
        let at = |name: &Value| name.as_str().filter(|n| !n.is_empty()).map(|n| format!("@{n}")).unwrap_or_default();
        // who it's about: their handle as the workspace lists them now, else the ref's, else its summary's
        let who = |r: &Value, now: &Value| {
            let listed = list(&linked["members"]).iter().find(|m| !r["id"].is_null() && m["id"] == r["id"]);
            let listed = listed.map_or(&Value::Null, |m| &m["handle"]);
            [&now["handle"], &r["name"], listed].into_iter().map(at).find(|h| !h.is_empty())
        };
        let none = String::new;
        let (place, who, what, words) = match kind.as_str() {
            "postCreated" => {
                let post = &payload["post"];
                let blocks = list(&post["blocks"]);
                let first = blocks.iter().find_map(|b| b["text"]["markdown"].as_str());
                let words = said(first.or(post["preview"].as_str()).unwrap_or(""));
                let spawned = blocks.iter().map(|b| at(&b["spawn"]["agent"]["name"])).find(|n| !n.is_empty());
                let what = match (words.is_empty(), spawned) {
                    (false, _) => none(),
                    (_, Some(agent)) => format!("spawned {agent}"),
                    _ if blocks.iter().any(|b| b["files"].is_object()) => "shared a file".into(),
                    _ => "posted".into(),
                };
                (place, at(&post["author"]["name"]), what, words)
            }
            // one's first post is a line of its own (postCreated); a DM is opened, not made, and by nobody core names
            "channelCreated" if payload["channel"]["kind"] == "KIND_DM" => return None,
            "channelCreated" => {
                let by =
                    [&payload["post"]["author"], &payload["channel"]["createdBy"]].into_iter().find(|m| m.is_object());
                let by = by.and_then(|by| who(by, &Value::Null)).unwrap_or_default();
                (channel_tag(&payload["channel"], linked), by, "new channel".into(), none())
            }
            k @ ("itemCreated" | "itemUpdated") => {
                let item = payload.as_object().and_then(|o| o.values().next()).unwrap_or(&Value::Null);
                let named = item["ref"].as_str().or(item["key"].as_str()).unwrap_or("?");
                let how = if k == "itemCreated" { "new".to_string() } else { text(&item["work"]["state"]["name"]) };
                (named.into(), none(), or_q(&how).into(), text(&item["work"]["title"]))
            }
            // what moved where, and who moved it: a bare "item moved" said neither (pt14nix's pass on nixos, PT-14)
            "itemMoved" => {
                let m = &payload["move"];
                let named = text(&m["item"]["name"]);
                let name = |k: &str| m[k]["name"].as_str();
                let (named, moved) = match (name("fromState"), name("toState"), name("toProject")) {
                    (Some(from), Some(to), _) => (named, format!("{from} → {to}")),
                    (_, _, Some(project)) => {
                        (m["oldRef"].as_str().map_or(named, str::to_string), format!("moved to {project}"))
                    }
                    _ => (named, "moved".into()),
                };
                let item = ["task", "epic", "project", "initiative"].iter().find_map(|k| payload.get(*k));
                (named, at(&m["by"]["name"]), moved, item.map(|i| text(&i["work"]["title"])).unwrap_or_default())
            }
            // an extension someone added, installed or signed in to; one a node changed by itself as it started is
            // left out, as `node_updated` is: a restart said "extension updated" for each, fifty lines (PT-14)
            "extensionUpdated" => {
                let by = payload["by"]["name"].as_str()?;
                let change = text(&payload["change"]).replace("CHANGE_", "").to_lowercase().replace('_', " ");
                (none(), format!("@{by}"), format!("{} {}", or_q(&change), text(&payload["extension"]["id"])), none())
            }
            // who joined or left, and whose profile or settings changed: a bare "member created" or "agent updated"
            // named nobody (pt14nix's pass on nixos, PT-17)
            "memberCreated" => (none(), who(&payload["member"], &payload["now"])?, "joined".into(), none()),
            "memberUpdated" => {
                let how = if payload["now"].is_null() { "left" } else { "profile changed" };
                (none(), who(&payload["member"], &payload["now"])?, how.into(), none())
            }
            "agentUpdated" => (none(), who(&Value::Null, &payload["agent"])?, "settings changed".into(), none()),
            k @ ("projectArchived" | "projectRestored") => {
                let how = if k == "projectArchived" { "archived" } else { "restored" };
                let p = &payload["project"];
                (p["key"].as_str()?.into(), none(), how.into(), text(&p["work"]["title"]))
            }
            k @ ("channelUpdated" | "channelArchived" | "channelRestored") => {
                let how = if k == "channelUpdated" { "Changed" } else { k.trim_start_matches("channel") };
                (channel_tag(&payload["channel"], linked), none(), how.to_lowercase(), none())
            }
            // anything else, where it happened; with nowhere to say, it names nothing and is left out
            k => (place, none(), spaced(k), none()),
        };
        if place.is_empty() && who.is_empty() {
            return None;
        }
        let number = |r: &Value| r["id"].as_str()?.split_once('_')?.1.parse::<u64>().ok();
        let link = number(&e["channel"]).zip(number(&payload["post"])).filter(|_| kind == "postCreated");
        let link = link.map(|(c, p)| format!("pointman://channel/{c}?post={p}")).unwrap_or_default();
        Some(Happened { id: text(&e["id"]), at: e["time"].as_str().map(str::to_string), place, who, what, words, link })
    }
}

/// An event's kind as words: `memberCreated` → "member created".
fn spaced(kind: &str) -> String {
    kind.chars().flat_map(|c| if c.is_uppercase() { vec![' ', c.to_ascii_lowercase()] } else { vec![c] }).collect()
}

/// A task in progress or in review, as ListTasks says (Projects).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    pub reference: String,
    /// Its project's key.
    pub project: String,
    pub title: String,
    pub state: String,
    pub review: bool,
    pub owner: String,
    pub updated: Option<String>,
}

impl Work {
    pub fn from(t: &Value) -> Work {
        let w = &t["work"];
        Work {
            reference: text(&t["ref"]),
            project: text(&t["project"]["name"]),
            title: one_line(&text(&w["title"])),
            state: text(&w["state"]["name"]),
            review: w["state"]["category"] == "CATEGORY_REVIEW",
            owner: text(&w["owner"]["name"]),
            updated: w["updatedAt"].as_str().map(str::to_string),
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
    /// Its account is out of usage (its harness's limit), till then if its node said.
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
    /// The run it's in now, as the Runs feed last read it.
    run: Option<&'a Run>,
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

    /// When it was last active: its session's state's start, else its run's start, else core's word (ListAvailable's
    /// last active, which a run starting doesn't move: `running 01:32` for a run from 03:52, cairn [28759]).
    fn when(&self, now: i64) -> String {
        if let Some(s) = self.session {
            return local_hhmm(s.since.as_deref());
        }
        self.started().or_else(|| self.last()).map(|t| day_or_time(t, now)).unwrap_or_default()
    }

    /// When the run it's at work in began.
    fn started(&self) -> Option<i64> {
        self.run.filter(|_| self.doing == Doing::Running).and_then(|r| r.started.as_deref()).and_then(epoch)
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
            (None, Doing::Running) => {
                let since = self.started().map(|t| format!(" since {}", day_or_time(t, now))).unwrap_or_default();
                out.push(format!("Running{since}{on}, in a run: it ends with its turn."))
            }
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
    /// When its state began (unix seconds): the time Agents and Machines show too, as the node told core.
    pub state_since: Option<f64>,
}

impl Local {
    /// One of `session.list`'s sessions.
    pub fn from(s: &Value) -> Local {
        Local {
            handle: text(&s["agent"]["name"]),
            pane: text(&s["pane"]),
            state: text(&s["state"]),
            since: s["since"].as_f64(),
            state_since: s["state_since"].as_f64(),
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
    /// Just its one screen, with no tabs (`pointman view runs`, EXT-276).
    only: bool,
    /// Where the list drew last, so a click finds its line.
    list: Cell<Rect>,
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
    /// The post a click or Enter picked on Activity: its link.
    link: Option<String>,
    /// The quiet agents shown too (`a`), not folded into one line.
    all: bool,
    /// Now, in unix seconds: what's quiet goes by it.
    clock: fn() -> i64,
    /// What the board's screens show (PT-6): runs, at work first; what happened, newest first; the projects' names by
    /// key and their open work. And what went wrong asking for each.
    runs: Vec<Run>,
    /// What waits on you, newest first (read as this machine's owner).
    needs: Vec<Need>,
    happened: Vec<Happened>,
    /// The channels Activity has shown, first seen first: each one's colour is its turn's (EXT-283)
    channels: Vec<String>,
    projects: HashMap<String, String>,
    work: Vec<Work>,
    feed_news: HashMap<Feed, String>,
    answered: std::collections::HashSet<Feed>,
}

impl View {
    /// Every screen, from Overview; or `only` one.
    pub fn new(here: &str, only: Option<Screen>) -> View {
        View {
            screen: only.unwrap_or(Screen::Overview),
            only: only.is_some(),
            list: Cell::default(),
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
            link: None,
            all: false,
            clock: now,
            runs: vec![],
            needs: vec![],
            happened: vec![],
            channels: vec![],
            projects: HashMap::new(),
            work: vec![],
            feed_news: HashMap::new(),
            answered: Default::default(),
        }
    }

    /// Whether the screen shows the agents, so [`follow`] asks core what they're up to (shipwright's review, [28142]).
    pub fn shows_agents(&self) -> bool {
        self.screen.shows_agents()
    }

    /// The screen showing, as its place in [`SCREENS`]: what [`follow`] and [`follow_feed`] ask for goes by it.
    pub fn on(&self) -> usize {
        self.screen.at()
    }

    /// What [`follow_feed`] got for a screen (PT-6). A failed ask keeps what it showed, and says why on it.
    pub fn took_feed(&mut self, feed: Feed, got: Result<Value, String>) {
        let picked = self.picked_key();
        let answer = match got {
            Ok(answer) => answer,
            Err(e) => {
                self.feed_news.insert(feed, e);
                return;
            }
        };
        self.feed_news.remove(&feed);
        self.answered.insert(feed);
        match feed {
            Feed::Runs => {
                let all = list(&answer["active"]).iter().chain(list(&answer["recent"]));
                let mut runs: Vec<Run> = all.map(|r| Run::from(r, &answer["linked"])).collect();
                let mut ids = std::collections::HashSet::new();
                runs.retain(|r| ids.insert(r.id.clone()));
                // at work first, then the newest
                runs.sort_by(|a, b| b.running().cmp(&a.running()).then(b.started.cmp(&a.started)));
                self.runs = runs;
            }
            Feed::Needs => {
                let posts = list(&answer["items"]).iter().map(|i| Need::from_item(i, &answer["linked"]));
                let records = list(&answer["records"]).iter().map(|r| Need::from_record(r, &answer["linked"]));
                let mut needs: Vec<Need> = posts.chain(records).collect();
                needs.sort_by_key(|n| std::cmp::Reverse(n.at.as_deref().and_then(epoch)));
                self.needs = needs;
            }
            Feed::Activity => {
                if answer["fresh"] == true {
                    self.happened.clear();
                }
                // a channel whole in one of them (made, renamed, archived) isn't in core's summaries beside them
                let whole = |e: &Value| {
                    let made = ["channelCreated", "channelUpdated", "channelArchived", "channelRestored"];
                    made.iter().map(|k| &e[*k]["channel"]).find(|c| c.is_object()).cloned()
                };
                let whole: Vec<Value> = list(&answer["events"]).iter().filter_map(whole).collect();
                let linked = merged(&answer["linked"], &json!({"channels": whole}));
                let new: Vec<Happened> =
                    list(&answer["events"]).iter().rev().filter_map(|e| Happened::from(e, &linked)).collect();
                for h in new.iter().rev().filter(|h| h.place.starts_with('#')) {
                    if !self.channels.contains(&h.place) {
                        self.channels.push(h.place.clone());
                    }
                }
                self.happened.splice(0..0, new);
                self.happened.truncate(KEEP);
            }
            Feed::Projects => {
                self.projects =
                    list(&answer["projects"]).iter().map(|p| (text(&p["key"]), text(&p["work"]["title"]))).collect();
                self.work = list(&answer["tasks"]).iter().map(Work::from).collect();
            }
        }
        self.repick(picked);
    }

    /// The projects with work open, the most first, each with its name and its tasks: in review first, then the most
    /// lately changed.
    fn open_projects(&self) -> Vec<(&str, &str, Vec<&Work>)> {
        let mut keys: Vec<&str> = self.work.iter().map(|w| w.project.as_str()).collect();
        keys.sort_unstable();
        keys.dedup();
        let mut out: Vec<(&str, &str, Vec<&Work>)> = keys
            .into_iter()
            .map(|key| {
                let mut tasks: Vec<&Work> = self.work.iter().filter(|w| w.project == key).collect();
                tasks.sort_by(|a, b| b.review.cmp(&a.review).then(b.updated.cmp(&a.updated)));
                (key, self.projects.get(key).map_or("", String::as_str), tasks)
            })
            .collect();
        out.sort_by(|a, b| b.2.len().cmp(&a.2.len()).then(a.0.cmp(b.0)));
        out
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

    /// The post a click or Enter picked on Activity, once: its link, to open in the app (EXT-285).
    pub fn take_link(&mut self) -> Option<String> {
        self.link.take()
    }

    fn open_post(&mut self) {
        let picked = self.happened.get(self.picked).filter(|h| self.screen == Screen::Activity && !h.link.is_empty());
        self.link = picked.map(|h| h.link.clone());
    }

    /// Something to say after a session was open: why it closed, in the news.
    pub fn said(&mut self, what: Result<String, String>) {
        self.news = what;
    }

    /// What the last ask got ([`follow`]'s: ListNodes' answer, with the registry's `agents` and what core says each
    /// is up to, `available`; why those couldn't be read, `unread`; or that they're still to come, `asking`), at `at` (HH:MM). A failed ask keeps everything
    /// from before.
    pub fn took(&mut self, got: Result<Value, String>, at: &str) {
        let picked = self.picked_key();
        match got {
            Ok(answer) => {
                self.machines = list(&answer["nodes"]).iter().map(|n| Machine::from(n, &answer["linked"])).collect();
                // the agents from before when they couldn't be read this time, and why
                self.news = match answer["unread"].as_str() {
                    Some(why) => Err(why.to_string()),
                    None if answer["asking"] == true => Ok("asking for the agents…".into()),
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
                    None if self.at_work(&a.handle) => Doing::Running,
                    None if a.wakes => Doing::Wakes,
                    None => return None,
                };
                let machine = m.map_or_else(|| a.machine.clone(), |m| m.name.clone());
                let uses = m.and_then(|m| m.memory_of(&a.handle));
                Some(Row { handle: a.handle.clone(), machine, doing, session, seen, run: self.run_of(&a.handle), uses })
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
                    run: self.run_of(&s.handle),
                    uses: m.memory_of(&s.handle),
                });
            }
        }
        all.sort_by(|a, b| (a.doing, &a.handle, &a.machine).cmp(&(b.doing, &b.handle, &b.machine)));
        all
    }

    /// The run an agent is in now, as the Runs feed last read it.
    fn run_of(&self, handle: &str) -> Option<&Run> {
        self.runs.iter().find(|r| r.running() && r.agent == handle)
    }

    /// Whether an agent with no session is at work: in a run, once the Runs feed has answered, else as core's presence
    /// says. Presence stays a few minutes after a run ends and lags one starting, so Agents said 13 running while Runs
    /// said 8 at work (pt14nix's pass on nixos, PT-17).
    fn at_work(&self, handle: &str) -> bool {
        match self.answered.contains(&Feed::Runs) {
            true => self.run_of(handle).is_some(),
            false => self.seen.get(handle).is_some_and(|s| s.working),
        }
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

    /// A list's title, and how many of its agents are quiet: its fold line is at the bottom, past what a short
    /// terminal shows (cairn's clean-up at 80×24, PT-14).
    fn folded(&self, title: String) -> String {
        match self.quiet() {
            0 => title,
            n => format!("{title} · {n} quiet"),
        }
    }

    /// The Agents box's title: how many are running of every agent, quiet ones too, and how many are quiet (cairn's
    /// review, PT-14: "of" the ones shown read as all of them, fewer than the quiet). "12/170", so at 80 columns
    /// there's room for a digit more of each (pt14nix, [28477]).
    fn agents_title(&self, rows: &[Row]) -> String {
        let running = rows.iter().filter(|r| r.doing == Doing::Running).count();
        self.folded(format!("Agents · {running}/{} running", self.every_row().len()))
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
            Screen::Runs => self.runs.len(),
            Screen::Needs => self.needs.len(),
            Screen::Activity => self.happened.len(),
            Screen::Projects => self.open_projects().len(),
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
            Screen::Runs => self.runs.get(self.picked).map(|r| r.id.clone()),
            Screen::Needs => self.needs.get(self.picked).map(|n| n.id.clone()),
            Screen::Activity => self.happened.get(self.picked).map(|h| h.id.clone()),
            Screen::Projects => self.open_projects().get(self.picked).map(|p| p.0.to_string()),
            _ => None,
        }
    }

    /// The pick back on the line it was on ([`View::picked_key`]), else as near as the list allows.
    fn repick(&mut self, key: Option<String>) {
        let at = key.and_then(|k| match self.screen {
            Screen::Machines => self.machines.iter().position(|m| m.name == k),
            Screen::Agents => self.rows().iter().position(|r| format!("@{}@{}", r.handle, r.machine) == k),
            Screen::Chat => self.talks().iter().position(|t| talk_key(t) == k),
            Screen::Runs => self.runs.iter().position(|r| r.id == k),
            Screen::Needs => self.needs.iter().position(|n| n.id == k),
            Screen::Activity => self.happened.iter().position(|h| h.id == k),
            Screen::Projects => self.open_projects().iter().position(|p| p.0 == k),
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
            KeyCode::Tab | KeyCode::BackTab if self.only => {}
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
            KeyCode::Enter if !self.keys => self.open_post(),
            _ => {}
        }
        true
    }

    /// A click picks its line, and opens a post's in the app; the wheel moves the pick (one screen alone: elsewhere the
    /// terminal's own mouse selects).
    pub fn mouse(&mut self, m: MouseEvent) {
        let last = self.lines().saturating_sub(1);
        match m.kind {
            MouseEventKind::ScrollDown => self.picked = (self.picked + 1).min(last),
            MouseEventKind::ScrollUp => self.picked = self.picked.saturating_sub(1),
            MouseEventKind::Down(MouseButton::Left) if !self.keys => {
                let rows = self.list.get().inner(Margin::new(1, 1));
                if rows.contains((m.column, m.row).into()) {
                    // each draw scrolls from the top, only as far as shows the pick
                    let first = (self.picked + 1).saturating_sub(rows.height.into());
                    let line = first + usize::from(m.row - rows.y);
                    if line <= last {
                        self.picked = line;
                        self.open_post();
                    }
                }
            }
            _ => {}
        }
    }

    fn go(&mut self, screen: Screen) {
        self.screen = screen;
        self.picked = 0;
    }

    pub fn draw(&self, f: &mut Frame) {
        let head = Constraint::Length(if self.only { 0 } else { 1 });
        let [top, tabs, body, bottom] =
            Layout::vertical([head, head, Constraint::Min(3), Constraint::Length(1)]).areas(f.area());
        if !self.only {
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
        }
        match self.screen {
            Screen::Overview => self.overview(f, body),
            Screen::Agents => self.agents(f, body),
            Screen::Chat => self.chat(f, body),
            Screen::Runs => self.runs(f, body),
            Screen::Needs => self.needs(f, body),
            Screen::Activity => self.activity(f, body),
            Screen::Projects => self.projects(f, body),
            Screen::Machines => self.machines(f, body),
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
        let tabs = if self.only { "" } else { "tab/⇧tab screens  " };
        let open = if matches!(self.screen, Screen::Chat | Screen::Activity) { "enter open  " } else { "" };
        let hint = format!(" {tabs}j/k move  {open}? keys  q quit");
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
        let [left, right] = halves(area, 50);
        let [machines, agents] =
            Layout::vertical([Constraint::Length(self.machines.len() as u16 + 2), Constraint::Min(3)]).areas(left);
        let [needs, runs, activity] =
            Layout::vertical([Constraint::Ratio(1, 3), Constraint::Ratio(1, 3), Constraint::Ratio(1, 3)]).areas(right);
        let lines: Vec<Line> = self.machines.iter().map(machine_line).collect();
        f.render_widget(Paragraph::new(lines).block(boxed("Machines")), machines);
        let rows = self.rows();
        let now = (self.clock)();
        let lines: Vec<Line> = rows.iter().map(|r| row_line(r, now)).chain(self.fold_line()).collect();
        f.render_widget(Paragraph::new(lines).block(boxed(&self.agents_title(&rows))), agents);
        // what waits on you, newest first; the runs at work, what each is doing; then what happened, newest first
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines: Vec<Line> = self.needs.iter().map(|n| need_line(n, now)).collect();
        if lines.is_empty() {
            lines.push(Line::from(self.feed_line(Feed::Needs, "Nothing waits on you.")).style(dim));
        }
        f.render_widget(Paragraph::new(lines).block(boxed(&self.needs_title())), needs);
        let at_work: Vec<&Run> = self.runs.iter().filter(|r| r.running()).collect();
        let mut lines: Vec<Line> = at_work
            .iter()
            .map(|r| {
                Line::from(vec![
                    Span::styled(format!("@{:<14} ", r.agent), Style::new().fg(Color::Yellow)),
                    Span::raw(if r.activity.is_empty() { r.place() } else { r.activity.clone() }),
                ])
            })
            .collect();
        if lines.is_empty() {
            lines.push(Line::from(self.feed_line(Feed::Runs, "No runs at work.")).style(dim));
        }
        let title = format!("Runs · {} at work", at_work.len());
        f.render_widget(Paragraph::new(lines).block(boxed(&title)), runs);
        let mut lines = happened_lines(&self.happened, &self.channels, activity.width);
        if lines.is_empty() {
            lines.push(Line::from(self.feed_line(Feed::Activity, "Nothing yet.")).style(dim));
        }
        f.render_widget(Paragraph::new(lines).block(boxed("Activity")), activity);
    }

    /// A list with its picked line lit; none lit when it has nothing to pick (a fold line alone).
    fn picked_list(&self, f: &mut Frame, area: Rect, title: &str, items: Vec<ListItem>, picked: Option<usize>) {
        self.list.set(area);
        let mut state = ListState::default().with_selected(picked);
        let list = List::new(items)
            .block(boxed(title))
            // darker than DarkGray, which a line's time is written in
            .highlight_style(Style::new().bg(Color::Indexed(238)).add_modifier(Modifier::BOLD));
        f.render_stateful_widget(list, area, &mut state);
    }

    /// What an empty feed says: still asking, why it couldn't be read, or `none`.
    fn feed_line(&self, feed: Feed, none: &str) -> String {
        match self.feed_news.get(&feed) {
            Some(e) => one_line(e),
            None if !self.answered.contains(&feed) => "asking…".into(),
            None => none.into(),
        }
    }

    /// Every run at work, then the newest; the picked one's what, where and how it went beside them (PT-6).
    fn runs(&self, f: &mut Frame, area: Rect) {
        let [left, right] = halves(area, 45);
        let items: Vec<ListItem> = self.runs.iter().map(|r| ListItem::new(run_line(r))).collect();
        let running = self.runs.iter().filter(|r| r.running()).count();
        let title = format!("Runs · {running} at work");
        self.picked_list(f, left, &title, items, (!self.runs.is_empty()).then_some(self.picked));
        let dim = Style::new().fg(Color::DarkGray);
        let now = (self.clock)();
        let mut lines = vec![];
        match self.runs.get(self.picked) {
            Some(r) => {
                lines.push(Line::from(vec![
                    Span::styled(format!("@{}", r.agent), Style::new().add_modifier(Modifier::BOLD)),
                    Span::styled(format!("  {}", r.id), dim),
                ]));
                let took = took(r.started.as_deref(), r.finished.as_deref(), now);
                lines.push(Line::from(match &r.finished {
                    Some(at) if !r.running() => format!("{} at {}, after {took}.", cap(&r.state), local_hhmm(Some(at))),
                    _ => format!("{} since {}, for {took}.", cap(&r.state), local_hhmm(r.started.as_deref())),
                }));
                lines.push(Line::from(format!("In {}.", or_q(&r.place()))));
                if !r.item.is_empty() {
                    lines.push(Line::from(format!("On {}.", r.item)));
                }
                if !r.woke_by.is_empty() {
                    lines.push(Line::from(vec![Span::styled("Woken by: ", dim), Span::raw(r.woke_by.clone())]));
                }
                lines.push(Line::from(""));
                if r.running() && !r.activity.is_empty() {
                    lines.push(Line::from(format!("Now: {}", r.activity)));
                }
                if !r.error.is_empty() {
                    lines.push(Line::from(r.error.clone()).style(Style::new().fg(Color::Red)));
                } else if !r.running() && !r.summary.is_empty() {
                    lines.extend(r.summary.lines().take(8).map(|l| Line::from(l.to_string())));
                }
                let mut counts = vec![];
                if let Some(n) = r.steps {
                    counts.push(format!("{n} steps"));
                }
                if let Some(usd) = r.cost.filter(|c| *c > 0.0) {
                    counts.push(format!("${usd:.2}"));
                }
                if !counts.is_empty() {
                    lines.push(Line::from(counts.join(" · ")).style(dim));
                }
            }
            None => lines.push(Line::from(self.feed_line(Feed::Runs, "No runs yet.")).style(dim)),
        }
        if let (Some(e), false) = (self.feed_news.get(&Feed::Runs), self.runs.is_empty()) {
            lines.push(Line::from(""));
            lines.push(Line::from(one_line(e)).style(Style::new().fg(Color::Red)));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed("")), right);
    }

    /// "Needs you · 3", and why it couldn't be read again when it shows what it read before.
    fn needs_title(&self) -> String {
        let title = format!("{} · {}", Screen::Needs.name(), self.needs.len());
        match self.feed_news.get(&Feed::Needs) {
            Some(e) if !self.needs.is_empty() => format!("{title} · {}", one_line(e)),
            _ => title,
        }
    }

    /// What waits on you, newest first: decisions, questions and requests for you, runs your posts woke that are
    /// stuck, and what agents and workflows raised for you; the picked one's words whole beside them (PT-6).
    fn needs(&self, f: &mut Frame, area: Rect) {
        let [left, right] = halves(area, 55);
        let now = (self.clock)();
        let dim = Style::new().fg(Color::DarkGray);
        let mut items: Vec<ListItem> = self.needs.iter().map(|n| ListItem::new(need_line(n, now))).collect();
        if items.is_empty() {
            items.push(ListItem::new(Line::from(self.feed_line(Feed::Needs, "Nothing waits on you.")).style(dim)));
        }
        self.picked_list(f, left, &self.needs_title(), items, (!self.needs.is_empty()).then_some(self.picked));
        let mut lines = vec![];
        if let Some(n) = self.needs.get(self.picked) {
            lines.push(Line::from(vec![
                Span::styled(cap(&n.kind), need_style(&n.kind).add_modifier(Modifier::BOLD)),
                Span::styled(format!("  {}", n.id), dim),
            ]));
            lines.push(Line::from(n.what.trim_start().to_string()));
            let when = n.at.as_deref().and_then(epoch).map(|t| day_and_time(t, now));
            lines.push(Line::from(format!("At {}.", when.unwrap_or_else(|| "?".into()))).style(dim));
            lines.push(Line::from(""));
            lines.extend(n.full.lines().take(16).map(|l| Line::from(l.to_string())));
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(boxed("")), right);
    }

    /// Everything that happened that you may see, newest first, your DMs too: posts, channels, tasks and the rest
    /// (PT-6), read as this machine's owner.
    fn activity(&self, f: &mut Frame, area: Rect) {
        let lines = happened_lines(&self.happened, &self.channels, area.width);
        let mut items: Vec<ListItem> = lines.into_iter().map(ListItem::new).collect();
        if items.is_empty() {
            let dim = Style::new().fg(Color::DarkGray);
            items.push(ListItem::new(Line::from(self.feed_line(Feed::Activity, "Nothing yet.")).style(dim)));
        }
        let title = match self.feed_news.get(&Feed::Activity) {
            Some(e) if !self.happened.is_empty() => format!("Activity · newest first · {}", one_line(e)),
            _ => "Activity · newest first".to_string(),
        };
        self.picked_list(f, area, &title, items, (!self.happened.is_empty()).then_some(self.picked));
    }

    /// Each project with work open, and the picked one's tasks in review and in progress beside them (PT-6).
    fn projects(&self, f: &mut Frame, area: Rect) {
        let [left, right] = halves(area, 40);
        let open = self.open_projects();
        let items: Vec<ListItem> = open
            .iter()
            // the count before the name, so a narrow terminal cuts the name, not the count
            .map(|(key, name, tasks)| ListItem::new(format!("{key:<6} {:>3}  {name}", tasks.len())))
            .collect();
        let title = format!("Projects · {} with work open", open.len());
        self.picked_list(f, left, &title, items, (!open.is_empty()).then_some(self.picked));
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines = vec![];
        match open.get(self.picked) {
            Some((key, name, tasks)) => {
                lines.push(Line::from(Span::styled(
                    format!("{key} · {}", or_q(name)),
                    Style::new().add_modifier(Modifier::BOLD),
                )));
                let review = tasks.iter().filter(|t| t.review).count();
                lines.push(Line::from(format!("{} in progress · {review} in review", tasks.len() - review)).style(dim));
                // above the tasks, which run past the bottom on a big project
                if let Some(e) = self.feed_news.get(&Feed::Projects) {
                    lines.push(Line::from(one_line(e)).style(Style::new().fg(Color::Red)));
                }
                lines.push(Line::from(""));
                // a line each, its title cut at the edge
                for t in tasks {
                    let style = if t.review { Style::new().fg(Color::Magenta) } else { Style::new().fg(Color::Yellow) };
                    let owner = if t.owner.is_empty() { String::new() } else { format!("@{}", t.owner) };
                    lines.push(Line::from(vec![
                        Span::styled(format!("{:<9}", t.reference), Style::new().add_modifier(Modifier::BOLD)),
                        Span::styled(format!("{:<12}", t.state), style),
                        Span::styled(format!("{owner:<15} "), dim),
                        Span::raw(t.title.clone()),
                    ]));
                }
            }
            None => lines
                .push(Line::from(self.feed_line(Feed::Projects, "No task is in progress or in review.")).style(dim)),
        }
        f.render_widget(Paragraph::new(lines).block(boxed("")), right);
    }

    fn agents(&self, f: &mut Frame, area: Rect) {
        // half, as on Overview: at 80 columns its title and a line's machine fit
        let [left, right] = halves(area, 50);
        let rows = self.rows();
        let now = (self.clock)();
        let items: Vec<ListItem> =
            rows.iter().map(|r| ListItem::new(row_line(r, now))).chain(self.fold_line().map(ListItem::new)).collect();
        self.picked_list(f, left, &self.agents_title(&rows), items, (!rows.is_empty()).then_some(self.picked));
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines = vec![];
        if let Some(r) = rows.get(self.picked) {
            lines.push(Line::from(Span::styled(format!("@{}", r.handle), Style::new().add_modifier(Modifier::BOLD))));
            lines.extend(r.about(now).into_iter().map(Line::from));
            if let Some(mb) = r.uses {
                lines.push(Line::from(format!("Uses {}.", memory(mb))));
            }
            lines.push(Line::from(""));
            lines.push(Line::from("Its runs, step by step, are on Runs.").style(dim));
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
        let [left, right] = halves(area, 45);
        let talks = self.talks();
        let now = (self.clock)();
        let room = usize::from(left.width.saturating_sub(2));
        let items: Vec<ListItem> = talks
            .iter()
            .map(|t| match t {
                Talk::Session(l) => ListItem::new(local_line(l)),
                Talk::Without(r) => ListItem::new(without_line(r, now, room)),
            })
            .chain(self.fold_line().map(ListItem::new))
            .collect();
        let title = self.folded(format!("Agents on {}", self.here));
        self.picked_list(f, left, &title, items, (!talks.is_empty()).then_some(self.picked));
        let dim = Style::new().fg(Color::DarkGray);
        let mut lines = vec![];
        match talks.get(self.picked) {
            Some(Talk::Session(l)) => {
                lines.push(Line::from(Span::styled(l.who(), Style::new().add_modifier(Modifier::BOLD))));
                lines.push(Line::from(format!("{} since {}", or_q(&l.state), since(l.state_since))));
                lines.push(Line::from(format!("Its session began at {}.", since(l.since))));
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
        let [left, right] = halves(area, 38);
        let items: Vec<ListItem> = self.machines.iter().map(|m| ListItem::new(machine_name(m))).collect();
        let picked = (!items.is_empty()).then_some(self.picked);
        self.picked_list(f, left, "Machines", items, picked);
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

/// Side by side, the left `percent` of it; one above the other on a phone's width (EXT-276), where half cuts every line.
fn halves(area: Rect, percent: u16) -> [Rect; 2] {
    let both = [Constraint::Percentage(percent), Constraint::Percentage(100 - percent)];
    if area.width < NARROW { Layout::vertical(both) } else { Layout::horizontal(both) }.areas(area)
}

fn boxed(title: &str) -> Block<'_> {
    let b = Block::bordered().border_style(Style::new().fg(Color::DarkGray));
    if title.is_empty() {
        b
    } else {
        b.title(format!(" {title} "))
    }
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

/// @agent state HH:MM “channel”, a run.
fn run_line(r: &Run) -> Line<'static> {
    let style = match r.state.as_str() {
        "running" | "stopping" => Style::new().fg(Color::Yellow),
        "failed" => Style::new().fg(Color::Red),
        _ => Style::new().fg(Color::DarkGray),
    };
    let channel = &r.channel;
    Line::from(vec![
        Span::raw(format!("@{:<14} ", r.agent)),
        Span::styled(format!("{:<8}", r.state), style),
        Span::raw(format!(" {:<6} {channel}", local_hhmm(r.started.as_deref()))),
    ])
}

/// What happened, a line each, in columns (EXT-283; James: "easier to parse with colour and spacing"): HH:MM, where,
/// who, and what they said, or in grey what they did. A column is as wide as its longest, up to its share of `width`.
fn happened_lines(all: &[Happened], channels: &[String], width: u16) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let widest = |of: fn(&Happened) -> &str, most: usize| {
        all.iter().map(|h| Span::raw(of(h)).width()).max().unwrap_or(0).min(most)
    };
    let place = widest(|h| &h.place, (width / 4).clamp(10, 24));
    let who = widest(|h| &h.who, (width / 6).clamp(8, 16));
    let grey = Style::new().fg(Color::DarkGray);
    let line = |h: &Happened| {
        let mut spans = vec![
            Span::styled(format!("{}  ", local_hhmm(h.at.as_deref())), grey),
            Span::styled(column(&h.place, place), Style::new().fg(place_colour(&h.place, channels))),
            Span::styled(column(&h.who, who), Style::new().add_modifier(Modifier::BOLD)),
        ];
        if !h.what.is_empty() {
            spans.push(Span::styled(format!("{}  ", h.what), grey));
        }
        spans.push(Span::raw(h.words.clone()));
        Line::from(spans)
    };
    all.iter().map(line).collect()
}

/// `s` in a column `wide` across, cut with … when it's longer, and the gap after it.
fn column(s: &str, wide: usize) -> String {
    let across = |s: &str| Span::raw(s).width();
    let mut out = s.to_string();
    if across(&out) > wide {
        while across(&out) >= wide.max(1) {
            out.pop();
        }
        out.push('…');
    }
    let gap = wide.saturating_sub(across(&out)) + 2;
    out + &" ".repeat(gap)
}

/// A channel's own colour, the same on every line, so its lines are found at a glance: the next one as each is first
/// seen, so two share one only past five. A task's or a DM's is plain. None is yellow or red: at work, or failed.
fn place_colour(place: &str, channels: &[String]) -> Color {
    const EACH: [Color; 5] = [Color::Cyan, Color::Magenta, Color::Green, Color::Blue, Color::Indexed(216)];
    channels.iter().position(|c| c == place).map_or(Color::Gray, |n| EACH[n % EACH.len()])
}

/// A need's kind's colour: red for what failed or stopped, grey for what's done, else yellow.
fn need_style(kind: &str) -> Style {
    match kind {
        "failed" | "stuck" | "offline" => Style::new().fg(Color::Red),
        "done" | "working" => Style::new().fg(Color::DarkGray),
        _ => Style::new().fg(Color::Yellow),
    }
}

/// Its day or time, its kind, who and where: its words, something waiting on you.
fn need_line(n: &Need, now: i64) -> Line<'static> {
    let when = n.at.as_deref().and_then(epoch).map(|t| day_or_time(t, now)).unwrap_or_else(|| "?".into());
    let mut spans = vec![
        Span::styled(format!("{when:<6} "), Style::new().fg(Color::DarkGray)),
        Span::styled(format!("{:<9}", n.kind), need_style(&n.kind)),
        Span::styled(n.what.clone(), Style::new().fg(Color::Gray)),
    ];
    if !n.words.is_empty() {
        spans.push(Span::raw(format!(": {}", n.words)));
    }
    Line::from(spans)
}

/// How long a run has gone on, or went on: "45 s", "12 min", "2 h 5 min".
fn took(started: Option<&str>, finished: Option<&str>, now: i64) -> String {
    let (Some(from), to) = (started.and_then(epoch), finished.and_then(epoch).unwrap_or(now)) else {
        return "?".into();
    };
    match (to - from).max(0) {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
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

/// @handle what it's doing, and that it has no session to open, if `room` columns have space to say so (at 80 it
/// was cut to a lone "n": cairn's review, PT-14): an agent on this machine, on Chat.
fn without_line(r: &Row, now: i64, room: usize) -> Line<'static> {
    let style =
        if r.doing == Doing::Running { Style::new().fg(Color::Yellow) } else { Style::new().fg(Color::DarkGray) };
    let dim = Style::new().fg(Color::DarkGray);
    let mut line = Line::from(vec![
        Span::styled(format!("{:<16} ", format!("@{}", r.handle)), Style::new().fg(Color::Gray)),
        Span::styled(format!("{:<8}", r.word()), style),
        Span::styled(format!(" {:<6}", r.when(now)), dim),
    ]);
    const NONE: &str = " no session";
    if line.width() + NONE.len() <= room {
        line.push_span(Span::styled(NONE, dim));
    }
    line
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

/// A time as HH:MM when it's today here, else its day and time: "31 Oct, 18:27". Today's said its time twice, "At
/// 18:19, 18:19." (pt14nix's pass on nixos, PT-17).
fn day_and_time(t: i64, now: i64) -> String {
    match day_or_time(t, now) {
        day if day == hhmm(t) => day,
        day => format!("{day}, {}", hhmm(t)),
    }
}

/// A time's day here: its year, month (0 for January) and day of the month.
#[cfg(unix)]
fn local_day(t: i64) -> Option<(i32, i32, i32)> {
    let t = t as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (!unsafe { libc::localtime_r(&t, &mut tm) }.is_null()).then_some((tm.tm_year, tm.tm_mon, tm.tm_mday))
}

/// Windows: the local clock isn't read yet (MB-358), as when it can't be.
#[cfg(windows)]
fn local_day(_t: i64) -> Option<(i32, i32, i32)> {
    None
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
        Span::raw(format!(" {}", since(l.state_since))),
    ])
}

/// When a session or its state began (unix seconds), as HH:MM here.
fn since(t: Option<f64>) -> String {
    t.map(|t| hhmm(t as i64)).unwrap_or_else(|| "?".into())
}

/// The keys, over the screen.
fn keys(f: &mut Frame, area: Rect) {
    let rows = [
        ("tab · ⇧tab", "Next or previous screen"),
        ("j k or arrows", "Move up and down"),
        ("enter", "Chat: open the session, live"),
        ("enter · click", "Activity: open the post in the app"),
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

/// A post's first line as it reads, without Markdown's marks: a link is its words, `#123` stays (EXT-283).
fn said(markdown: &str) -> String {
    static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#+\s+|!?\[([^\]]+)\]\([^)\s]+\)").unwrap());
    let line = one_line(markdown.trim_start());
    MARKS.replace_all(&line, "$1").replace("**", "").replace('`', "")
}

/// A post's link, opened where the person is (EXT-285). In a pane (`POINTMAN_LINKS=osc`, set by the TUI extension) this
/// runs on the pane's machine, maybe not theirs, so the page is told, by an OSC of its own. A terminal app of this
/// machine's (it sets TERM_PROGRAM; the node's sessions have none) opens it here; any other is only told the link.
fn open_link(link: &str) -> Result<String, String> {
    let set = |v: Option<std::ffi::OsString>| v.is_some_and(|v| !v.is_empty());
    if std::env::var("POINTMAN_LINKS").is_ok_and(|v| v == "osc") {
        let mut out = std::io::stdout();
        write!(out, "\x1b]7285;{link}\x07").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        return Ok("Opened in the app.".into());
    }
    if !set(std::env::var_os("TERM_PROGRAM")) || set(std::env::var_os("SSH_CONNECTION")) {
        return Ok(link.into());
    }
    let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    let quiet = std::process::Stdio::null;
    let ran = std::process::Command::new(opener).arg(link).stdin(quiet()).stdout(quiet()).stderr(quiet()).status();
    match ran {
        Ok(s) if s.success() => Ok("Opened in the app.".into()),
        _ => Err(format!("Couldn't open {link}")),
    }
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

/// The workspace, asked for once by whichever ask is first: the others wait for its answer.
type Workspace = Arc<Mutex<Option<String>>>;

fn workspace(known: &Workspace, core: &api::Core) -> Result<String> {
    let mut known = known.lock().unwrap();
    if known.is_none() {
        *known = Some(api::workspace(core)?);
    }
    Ok(known.clone().unwrap_or_default())
}

/// Two asks side by side: each waits on core, not on the other.
fn both<A: Send, B>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    std::thread::scope(|s| {
        let a = s.spawn(a);
        let b = b();
        (a.join().expect("an ask panicked"), b)
    })
}

/// Asks for the machines every few seconds, as this machine's node, while the view is open; and, while a screen shows
/// the agents (`on`: the screen showing), the registry's each minute and what core says each is up to every 30 s.
fn follow(tx: mpsc::Sender<Result<Value, String>>, on: Arc<AtomicUsize>, ws: Workspace) {
    let (mut agents, mut seen) = (Slow::default(), Slow::default());
    loop {
        let got = (|| -> Result<Value> {
            let board = super::board()?;
            let core = api::Core::with_timeout(&board.server, &board.token, Duration::from_secs(10))?;
            let ws = workspace(&ws, &core)?;
            // a page holds 200, more machines than a workspace has
            let req = json!({"workspace": {"id": ws}, "page": {"limit": 200}});
            let mut answer = super::typed::call(&core, "NodeService.ListNodes", req.clone())?;
            // and every agent, with what core says each is up to (a run, a DM's too): a node's sessions are only its
            // resident agents' (PT-13). Not reading them is said, and the machines still show.
            if SCREENS[on.load(Ordering::Relaxed) % SCREENS.len()].shows_agents() {
                use super::typed::every;
                if agents.asked.is_none() {
                    // the machines show meanwhile
                    let mut first = answer.clone();
                    first["asking"] = json!(true);
                    let _ = tx.send(Ok(first));
                }
                let all = |method: &str, list: &str| every(&core, method, req.clone(), list);
                both(
                    || agents.ask(AGENTS_EVERY, || all("AgentService.ListAgents", "agents")),
                    || seen.ask(SEEN_EVERY, || all("AvailableService.ListAvailable", "available")),
                );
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

/// Asks for one of the feeds the board's screens show (PT-6), as this machine's node, as an agent reads it (PT-3):
/// only while a screen shows it (`on`), at most every [`Feed::every`]. A thread each, so a slow answer holds up
/// nothing else's.
fn follow_feed(feed: Feed, tx: mpsc::Sender<(Feed, Result<Value, String>)>, on: Arc<AtomicUsize>, ws: Workspace) {
    let mut asked: Option<Instant> = None;
    // Activity's cursor, and when it last moved on
    let mut cursor: Option<(String, Instant)> = None;
    loop {
        let screen = SCREENS[on.load(Ordering::Relaxed) % SCREENS.len()];
        if feed.on(screen) && asked.is_none_or(|t| t.elapsed() >= feed.every()) {
            asked = Some(Instant::now());
            let got = (|| -> Result<Value> {
                let board = super::board()?;
                // a page of runs took core 5–17 s on 30 Oct
                let core = api::Core::with_timeout(&board.server, &board.token, Duration::from_secs(30))?;
                let ws = json!({"id": workspace(&ws, &core)?});
                match feed {
                    Feed::Runs => runs_now(&core, &ws),
                    // yours, read as this machine's owner with no card (James, thread 4555 [28663])
                    Feed::Needs => needs_now(&core.reading_as_owner(), &ws),
                    Feed::Activity => happened_since(&core.reading_as_owner(), &ws, &mut cursor),
                    Feed::Projects => open_work(&core, &ws),
                }
            })();
            if tx.send((feed, got.map_err(|e| format!("{e:#}")))).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Two answers' `linked`, each kind's list from both.
fn merged(a: &Value, b: &Value) -> Value {
    let mut out = a.clone();
    if !out.is_object() {
        out = json!({});
    }
    for (kind, more) in b.as_object().into_iter().flatten() {
        let mut both = list(&out[kind.as_str()]).to_vec();
        both.extend(list(more).iter().cloned());
        out[kind.as_str()] = json!(both);
    }
    out
}

/// The runs at work, and the newest few: a page each (a day's runs were 7 pages and over a minute, 30 Oct).
fn runs_now(core: &api::Core, ws: &Value) -> Result<Value> {
    let call = |req: Value| super::typed::call(core, "RunService.ListRuns", req);
    let (active, recent) = both(
        || call(json!({"workspace": ws, "active": true, "page": {"limit": 100}})),
        || call(json!({"workspace": ws, "page": {"limit": 30}})),
    );
    let (active, recent) = (active?, recent?);
    Ok(
        json!({"active": active["runs"], "recent": recent["runs"], "linked": merged(&active["linked"], &recent["linked"])}),
    )
}

/// What waits on this machine's owner, as `owner` reads it: their Needs you's posts, and the records raised for them.
fn needs_now(owner: &api::Core, ws: &Value) -> Result<Value> {
    let (items, records) = both(
        || super::typed::call(owner, "NeedsYouService.ListNeedsYou", json!({"workspace": ws})),
        || super::typed::call(owner, "NeedsYouService.ListNeedRecords", json!({"workspace": ws})),
    );
    let (items, records) = (items?, records?);
    Ok(json!({"items": items["items"], "records": records["needRecords"],
              "linked": merged(&items["linked"], &records["linked"])}))
}

/// What happened since Activity's cursor, without the [`NOISE`]. With no cursor, or one left for a minute (its screen
/// wasn't showing), from [`REWIND`] events before now, and `fresh`: what was shown goes.
fn happened_since(core: &api::Core, ws: &Value, cursor: &mut Option<(String, Instant)>) -> Result<Value> {
    let call = |req: Value| super::typed::call(core, "EventService.ListEvents", req);
    let fresh = cursor.as_ref().is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(60));
    let mut after = match cursor.take() {
        Some((after, _)) if !fresh => after,
        // without `after`, core gives only where now is: an event's id, and they count up
        _ => {
            let now = call(json!({"workspace": ws}))?;
            let n: u64 = text(&now["next"]["id"]).trim_start_matches("evt_").parse().unwrap_or(0);
            format!("evt_{}", n.saturating_sub(REWIND).max(1))
        }
    };
    let (mut events, mut linked) = (vec![], json!({}));
    // a page at a time up to now: a short page is the last
    for _ in 0..20 {
        let page = call(json!({"workspace": ws, "after": {"id": after}, "limit": 500, "skip": NOISE}))?;
        if page["gap"] == true {
            // too far behind: started again on the next ask
            return Ok(json!({"fresh": true, "events": [], "linked": {}}));
        }
        let got = list(&page["events"]);
        let last = got.len() < 500;
        events.extend(got.iter().cloned());
        linked = merged(&linked, &page["linked"]);
        if let Some(next) = page["next"]["id"].as_str().filter(|n| !n.is_empty()) {
            after = next.to_string();
        }
        if last {
            break;
        }
    }
    *cursor = Some((after, Instant::now()));
    Ok(json!({"fresh": fresh, "events": events, "linked": linked}))
}

/// The projects, and every task in progress or in review.
fn open_work(core: &api::Core, ws: &Value) -> Result<Value> {
    let open = |category: &str| {
        let req = json!({"workspace": ws, "category": category, "page": {"limit": 200}});
        super::typed::every(core, "TaskService.ListTasks", req, "tasks")
    };
    let (projects, (tasks, review)) = both(
        || super::typed::call(core, "ProjectService.ListProjects", json!({"workspace": ws})),
        || both(|| open("CATEGORY_ACTIVE"), || open("CATEGORY_REVIEW")),
    );
    let (projects, mut tasks) = (projects?, tasks?);
    tasks.extend(review?);
    Ok(json!({"projects": projects["projects"], "tasks": tasks}))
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
#[cfg(unix)]
fn readable(wait: Duration) -> bool {
    let mut fd = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
    // SAFETY: poll reads and writes only the one pollfd it's given, for at most `wait`
    let n = unsafe { libc::poll(&mut fd, 1, wait.as_millis().min(i32::MAX as u128) as libc::c_int) };
    n > 0 && fd.revents & (libc::POLLIN | libc::POLLHUP) != 0
}

/// Windows: keys aren't read this way yet (MB-358), so none is waiting.
#[cfg(windows)]
fn readable(_wait: Duration) -> bool {
    false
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
#[cfg(unix)]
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

/// Windows: a session's screen comes through its terminal, and terminals aren't there yet (MB-358).
#[cfg(windows)]
fn live(_node: &Path, _pane: &str, who: &str) -> Result<String, String> {
    Err(format!("{who}: {}", crate::compat::not_yet("terminals")))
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
pub fn run(only: Option<Screen>) -> Result<()> {
    anyhow::ensure!(std::io::stdout().is_terminal(), "the view draws on a terminal: run it in one");
    let here = super::board().map(|b| b.name).unwrap_or_else(|_| crate::config::short_hostname().unwrap_or_default());
    let mut view = View::new(&here, only);
    let (tx, rx) = mpsc::channel();
    // the screen it opens on, so nothing is asked for one that isn't shown
    let on = Arc::new(AtomicUsize::new(view.on()));
    let ws = Workspace::default();
    let (asks, known) = (on.clone(), ws.clone());
    std::thread::spawn(move || follow(tx, asks, known));
    let (to_view, board) = mpsc::channel();
    for feed in Feed::ALL {
        let (to_view, asks, known) = (to_view.clone(), on.clone(), ws.clone());
        std::thread::spawn(move || follow_feed(feed, to_view, asks, known));
    }
    let (to_local, local) = mpsc::channel();
    std::thread::spawn(move || follow_local(to_local));
    let node = crate::config::default_socket();
    let mut term = ratatui::try_init()?;
    // not on Chat: an open session would get the mouse's reports as typing
    let mouse = only.is_some_and(|s| s != Screen::Chat);
    if mouse {
        ratatui::crossterm::execute!(std::io::stdout(), event::EnableMouseCapture)?;
    }
    let ran = (|| -> Result<()> {
        loop {
            while let Ok(got) = rx.try_recv() {
                view.took(got, &hhmm(now()));
            }
            while let Ok(got) = local.try_recv() {
                view.took_local(got);
            }
            while let Ok((feed, got)) = board.try_recv() {
                view.took_feed(feed, got);
            }
            on.store(view.on(), Ordering::Relaxed);
            term.draw(|f| view.draw(f))?;
            if event::poll(Duration::from_millis(200))? {
                match event::read()? {
                    Event::Key(k) if !view.key(k) => return Ok(()),
                    Event::Mouse(m) => view.mouse(m),
                    _ => {}
                }
            }
            if let Some(link) = view.take_link() {
                view.said(open_link(&link));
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
    if mouse {
        let _ = ratatui::crossterm::execute!(std::io::stdout(), event::DisableMouseCapture);
    }
    ratatui::restore();
    ran
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn os(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_post_reads_without_its_marks() {
        assert_eq!(said("## **Release** [18](https://x.dev)"), "Release 18");
        assert_eq!(said("#123 is `live`"), "#123 is live");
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
        let mut v = View::new("studio", None);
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

    #[test]
    fn one_screen_alone_has_no_tabs_and_a_click_picks_its_line() {
        let mut v = View::new("studio", Some(Screen::Machines));
        v.took(Ok(nodes()), "14:00");
        let at = |kind, row| MouseEvent { kind, column: 3, row, modifiers: KeyModifiers::NONE };
        v.key(key(KeyCode::Tab));
        assert_eq!(v.screen(), Screen::Machines, "it stays on its screen");
        for (cols, below) in [(100, false), (44, true)] {
            v.picked = 0;
            let lines = drawn_at(&v, cols, 30);
            assert!(lines[0].contains("Machines") && !has(&lines, "Overview"), "{lines:?}");
            assert_eq!(v.list.get().width == cols, below, "at {cols} columns the details are below: {below}");
            v.mouse(at(MouseEventKind::Down(MouseButton::Left), 2));
            assert_eq!(v.picked, 1);
        }
        v.mouse(at(MouseEventKind::Down(MouseButton::Left), 9));
        assert_eq!(v.picked, 1, "no line there");
        v.mouse(at(MouseEventKind::ScrollUp, 2));
        assert_eq!(v.picked, 0);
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
        drawn_at(v, 100, 30)
    }

    fn drawn_at(v: &View, cols: u16, rows: u16) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(cols, rows)).unwrap();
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

    /// ListNeedsYou's and ListNeedRecords' answers, as [`needs_now`] gives them: a decision pm-cli put to you in
    /// “Feedback”, loupe's question in a DM, and a record raised about shipwright, blocked on you.
    fn needs() -> Value {
        let post = |id: &str, channel: &str, author: &str, at: &str, blocks: &[&str]| {
            let blocks: Vec<Value> = blocks.iter().map(|b| json!({"text": {"markdown": b}})).collect();
            json!({"id": id, "channel": {"id": channel}, "author": {"id": "mem_1", "name": author}, "createdAt": at,
                   "blocks": blocks})
        };
        json!({
            "items": [
                {"kind": "KIND_DECISION", "post": post("post_28200", "ch_4555", "pm-cli", "2026-10-30T12:01:51Z",
                                                        &["Which do you want?", "My pick is the first."])},
                {"kind": "KIND_QUESTION", "post": post("post_28700", "ch_9001", "loupe", "2026-10-31T02:10:00Z",
                                                        &["Can I install the Mac build now?"])},
            ],
            "records": [{"id": "deploy/creds", "state": "STATE_BLOCKED", "title": "Deploy waits on your key",
                         "msg": "Run /deploy add in the app.", "updatedAt": "2026-10-31T01:00:00Z",
                         "agent": {"id": "mem_30"}, "version": 3}],
            "linked": {
                "channels": [{"id": "ch_4555", "kind": "KIND_CHANNEL", "name": "Feedback"},
                             {"id": "ch_9001", "kind": "KIND_DM"}],
                "members": [{"id": "mem_30", "name": "shipwright"}],
            },
        })
    }

    /// James, thread 4555 [28663]: "Machine reads them, no card". Needs you lists what waits on you, newest first,
    /// a DM's question as one, and the picked one's words whole; Overview has them in a box.
    #[test]
    fn needs_you_lists_what_waits_on_you_newest_first() {
        let mut v = view();
        v.took(Ok(nodes()), "14:03");
        assert!(has(&drawn(&v), "asking…"), "before core answers");
        v.took_feed(Feed::Needs, Ok(needs()));
        assert!(has(&drawn(&v), "Needs you · 3"), "Overview's box: {:#?}", drawn(&v));
        for _ in 0..4 {
            v.key(key(KeyCode::Tab));
        }
        assert_eq!(v.screen(), Screen::Needs);
        let lines = drawn_at(&v, 200, 30);
        let at = |what: &str| lines.iter().position(|l| l.contains(what)).unwrap_or_else(|| panic!("{what}: {lines:#?}"));
        assert!(at("question @loupe in a DM: Can I install") < at("blocked  @shipwright Deploy waits"));
        assert!(at("blocked  @shipwright Deploy waits on your key: Run /deploy add") < at("decision @pm-cli in “Feedback”"));
        assert!(has(&lines, "Question  post_28700"), "the picked one beside the list: {lines:#?}");
        assert!(!has(&lines, "My pick is the first."), "a decision's later blocks only when it's picked");
        v.key(key(KeyCode::Down));
        v.key(key(KeyCode::Down));
        let lines = drawn_at(&v, 200, 30);
        assert!(has(&lines, "Decision  post_28200") && has(&lines, "My pick is the first."), "{lines:#?}");
    }

    #[test]
    fn needs_you_says_when_nothing_waits_or_why_it_cant_be_read() {
        let mut v = view();
        v.took(Ok(nodes()), "14:03");
        v.took_feed(Feed::Needs, Ok(json!({"items": [], "records": [], "linked": {}})));
        assert!(has(&drawn(&v), "Nothing waits on you."));
        v.took_feed(Feed::Needs, Ok(needs()));
        v.took_feed(Feed::Needs, Err("server: a node reads as its owner only on Needs you and events".into()));
        let lines = drawn_at(&v, 200, 30);
        assert!(has(&lines, "Needs you · 3 · server: a node reads"), "what it read stays, and why: {lines:#?}");
    }

    /// pt14nix's pass on nixos (PT-17): today's item said its time twice, "At 18:19, 18:19."; an older one says its day
    /// and time.
    #[test]
    fn needs_you_says_a_time_today_once_and_an_older_ones_day() {
        let detail = |clock: fn() -> i64| {
            let mut v = view();
            v.clock = clock;
            v.took(Ok(nodes()), "14:03");
            v.took_feed(Feed::Needs, Ok(needs()));
            for _ in 0..4 {
                v.key(key(KeyCode::Tab));
            }
            // the decision, the oldest: last
            v.key(key(KeyCode::Down));
            v.key(key(KeyCode::Down));
            let lines = drawn_at(&v, 200, 30);
            assert!(has(&lines, "Decision  post_28200"), "{lines:#?}");
            lines.into_iter().find(|l| l.contains("At ")).unwrap_or_default()
        };
        let t = epoch("2026-10-30T12:01:51Z").unwrap();
        let today = detail(|| epoch("2026-10-30T12:02:51Z").unwrap_or(0));
        assert!(today.contains(&format!("At {}.", hhmm(t))), "{today}");
        let older = detail(|| epoch("2026-11-02T12:02:51Z").unwrap_or(0));
        assert!(older.contains(&format!("At {}, {}.", day_or_time(t, t + 3 * 86_400), hhmm(t))), "{older}");
    }

    /// EXT-285 (James): a click on a message opens it in the app, Enter too; moving the pick, or a click elsewhere, doesn't.
    #[test]
    fn a_click_on_a_message_in_activity_opens_it() {
        let mut v = View::new("studio", Some(Screen::Activity));
        let post = |n: u64| json!({"id": format!("evt_{n}"), "time": "2026-12-31T06:00:00Z", "channel": {"id": "ch_84733"},
            "postCreated": {"post": {"id": format!("post_{n}"), "author": {"name": "james"},
                                     "blocks": [{"text": {"markdown": "hi"}}]}}});
        let joined = json!({"id": "evt_3", "time": "2026-12-31T06:00:00Z",
                            "memberCreated": {"member": {"id": "mem_4"}, "now": {"handle": "loupe"}}});
        v.took_feed(Feed::Activity, Ok(json!({"events": [post(1), post(2), joined]})));
        drawn(&v);
        let at = |kind, row| MouseEvent { kind, column: 9, row, modifiers: KeyModifiers::NONE };
        let click = MouseEventKind::Down(MouseButton::Left);
        v.mouse(at(click, 3));
        assert_eq!(v.take_link().as_deref(), Some("pointman://channel/84733?post=1"));
        assert_eq!(v.take_link(), None, "once");
        v.mouse(at(MouseEventKind::ScrollUp, 3));
        v.key(key(KeyCode::Down));
        v.key(key(KeyCode::Up));
        v.mouse(at(click, 12));
        assert_eq!(v.take_link(), None, "moving, or a click below the list");
        v.key(key(KeyCode::Enter));
        assert_eq!(v.take_link().as_deref(), Some("pointman://channel/84733?post=2"));
        v.mouse(at(click, 1));
        assert_eq!((v.picked, v.take_link()), (0, None), "who joined is no post");
        v.key(key(KeyCode::Char('?')));
        v.mouse(at(click, 2));
        assert_eq!(v.take_link(), None, "the keys are over the list");
    }

    /// Your DMs come into Activity, read as this machine's owner: one says it's in a DM.
    #[test]
    fn activity_says_a_dm_is_one() {
        let e = json!({"id": "evt_9", "time": "2026-10-31T02:00:00Z", "channel": {"id": "ch_9001"},
                       "inThread": {"id": "post_9002"},
                       "postCreated": {"post": {"author": {"name": "loupe"}, "blocks": [{"text": {"markdown": "Installed."}}]}}});
        let linked = json!({"channels": [{"id": "ch_9001", "kind": "KIND_DM"}]});
        let h = Happened::from(&e, &linked).unwrap();
        assert_eq!((h.place.as_str(), h.who.as_str(), h.words.as_str()), ("DM", "@loupe", "Installed."));
        // a channel someone made, with its first post: its name
        let made = json!({"id": "evt_10", "time": "2026-10-31T02:01:00Z", "channel": {"id": "ch_9100"},
                          "channelCreated": {"channel": {"id": "ch_9100", "kind": "KIND_CHANNEL", "name": "Mac  build",
                                                         "createdBy": {"id": "mem_290", "name": "loupe"}},
                                             "post": {"author": {"name": "loupe"},
                                                      "blocks": [{"text": {"markdown": "Can I install it?"}}]}}});
        let h = Happened::from(&made, &json!({})).unwrap();
        assert_eq!((h.place.as_str(), h.who.as_str(), h.what.as_str()), ("#Mac build", "@loupe", "new channel"));
    }

    /// James, thread 4555 [28188]: "if the tui can be opened that machine should have all the permission it needs to
    /// show everything". No screen waits on core: runs, what happened and projects are read as an agent reads them.
    #[test]
    fn no_screen_waits_on_core() {
        let mut v = view();
        v.took(Ok(board()), "12:00");
        for _ in SCREENS {
            let lines = drawn(&v);
            assert!(
                !has(&lines, "Comes once core") && !has(&lines, "PT-3") && !has(&lines, "Yours alone"),
                "{:?}: {lines:#?}",
                v.screen()
            );
            v.key(key(KeyCode::Tab));
        }
    }

    /// RunService.ListRuns' two pages, as [`runs_now`] gives them: @macnet at work (in both), @editor done, @cutout
    /// failed.
    fn runs() -> Value {
        let run = |id: &str, agent: &str, state: &str, started: &str| {
            json!({"id": id, "agent": {"id": "mem_1", "name": agent}, "state": state, "channel": {"id": "ch_26805"},
                   "trigger": {"id": "post_1"}, "startedAt": started})
        };
        let mut macnet = run("run_3", "macnet", "STATE_RUNNING", "2026-10-30T10:20:00Z");
        macnet["activity"] = json!("Building the Mac app\nstep 3");
        macnet["steps"] = json!(21);
        macnet["item"] = json!({"item": {"id": "task_1", "name": "MB-713"}, "how": "HOW_MENTIONED"});
        let mut editor = run("run_2", "editor", "STATE_DONE", "2026-10-30T10:30:00Z");
        editor["finishedAt"] = json!("2026-10-30T10:34:30Z");
        editor["summary"] = json!("Cut the intro.");
        editor["costUsd"] = json!(0.42);
        let mut cutout = run("run_1", "cutout", "STATE_FAILED", "2026-10-30T10:00:00Z");
        cutout["error"] = json!("out of usage");
        json!({
            "active": [macnet.clone()],
            "recent": [editor, macnet, cutout],
            "linked": {"channels": [{"id": "ch_26805", "kind": "KIND_CHANNEL", "name": "30Oct MacOS Opt"}],
                       "posts": [{"id": "post_1", "preview": "@macnet make it fast\nplease"}]},
        })
    }

    #[test]
    fn runs_show_those_at_work_first_then_the_newest() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        v.took_feed(Feed::Runs, Ok(runs()));
        let lines = drawn(&v);
        assert!(has(&lines, "Runs · 1 at work") && has(&lines, "@macnet         Building the Mac app"), "{lines:#?}");
        for _ in 0..3 {
            v.key(key(KeyCode::Tab));
        }
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        assert!(at("@macnet") < at("@editor") && at("@editor") < at("@cutout"), "{lines:#?}");
        let listed = |l: &String| l.chars().take(45).collect::<String>().contains("@macnet");
        assert_eq!(lines.iter().filter(|l| listed(l)).count(), 1, "once, though in both pages");
        // the picked run: what it's doing, where, on what, and what woke it
        assert!(has(&lines, "Running since") && has(&lines, "for 20 min"), "{lines:#?}");
        assert!(has(&lines, "In “30Oct MacOS Opt”.") && has(&lines, "On MB-713."), "{lines:#?}");
        assert!(has(&lines, "Woken by: @macnet make it fast") && !has(&lines, "please"), "{lines:#?}");
        assert!(has(&lines, "Now: Building the Mac app") && has(&lines, "21 steps"), "{lines:#?}");
        v.key(key(KeyCode::Char('j')));
        let lines = drawn(&v);
        assert!(has(&lines, "after 4 min") && has(&lines, "Cut the intro.") && has(&lines, "$0.42"), "{lines:#?}");
        v.key(key(KeyCode::Char('j')));
        assert!(has(&drawn(&v), "out of usage"));
        // a failed ask keeps the runs, and says why
        v.took_feed(Feed::Runs, Err("server: too slow".into()));
        let lines = drawn(&v);
        assert!(has(&lines, "@editor") && has(&lines, "server: too slow"), "{lines:#?}");
    }

    /// EventService.ListEvents' events, oldest first, as [`happened_since`] gives them.
    fn events(fresh: bool, ids: &[(u64, &str)]) -> Value {
        let events: Vec<Value> = ids
            .iter()
            .map(|(n, what)| match *what {
                "post" => json!({"id": format!("evt_{n}"), "time": "2026-10-30T10:39:00Z", "channel": {"id": "ch_4555"},
                    "postCreated": {"post": {"author": {"id": "mem_2", "name": "james"},
                    "blocks": [{"text": {"markdown": "the panels are all waiting\nsince 21 Oct"}}]}}}),
                "task" => json!({"id": format!("evt_{n}"), "time": "2026-10-30T10:40:00Z", "itemCreated": {"task": {"ref": "PT-14",
                    "work": {"title": "pm's panels wait on core", "state": {"name": "In progress"}}}}}),
                "moved" => json!({"id": format!("evt_{n}"), "time": "2026-10-30T10:42:00Z", "itemMoved": {"move": {
                    "item": {"id": "task_1384", "name": "MB-743"}, "fromState": {"name": "Backlog"}, "toState": {"name": "In progress"},
                    "by": {"id": "mem_290", "name": "loupe"}}, "task": {"ref": "MB-743", "work": {"title": "Two back buttons"}}}}),
                "restarted" => json!({"id": format!("evt_{n}"), "time": "2026-10-30T10:43:00Z", "extensionUpdated": {
                    "extension": {"id": "rota"}, "change": "CHANGE_CHANGED"}}),
                "installed" => json!({"id": format!("evt_{n}"), "time": "2026-10-30T10:44:00Z", "extensionUpdated": {
                    "extension": {"id": "tuis"}, "change": "CHANGE_INSTALLED", "by": {"id": "mem_2", "name": "james"}}}),
                _ => json!({"id": format!("evt_{n}"), "time": "2026-10-30T10:41:00Z", "memberCreated": {"member": {"id": "mem_40"},
                    "now": {"id": "mem_40", "kind": "KIND_AGENT", "handle": "pt14nix", "name": "pt14nix"}}}),
            })
            .collect();
        json!({"fresh": fresh, "events": events,
               "linked": {"channels": [{"id": "ch_4555", "kind": "KIND_CHANNEL", "name": "Feedback"}]}})
    }

    #[test]
    fn activity_shows_what_happened_newest_first() {
        let mut v = view();
        v.took_feed(Feed::Activity, Ok(events(true, &[(1, "post"), (2, "task")])));
        for _ in 0..6 {
            v.key(key(KeyCode::Tab));
        }
        assert_eq!(v.screen(), Screen::Activity);
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        assert!(
            has(&lines, "  #Feedback  @james  the panels are all waiting") && !has(&lines, "since 21 Oct")
        );
        assert!(at("  PT-14              new  pm's panels wait on core") < at("@james"), "newest first: {lines:#?}");
        // following on: the new on top, the pick staying on its line
        v.key(key(KeyCode::Char('j')));
        v.took_feed(Feed::Activity, Ok(events(false, &[(3, "member")])));
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        assert!(at("@pt14nix  joined") < at("PT-14"), "{lines:#?}");
        assert_eq!(v.happened[v.picked].id, "evt_1");
        // started again (it wasn't showing for a while): what was shown goes
        v.took_feed(Feed::Activity, Ok(events(true, &[(9, "member")])));
        assert_eq!(v.happened.len(), 1);
    }

    /// pt14nix's pass on nixos (PT-14): Activity was a column of bare "extension updated" after a node restarted, and
    /// "item moved" named nothing.
    #[test]
    fn activity_says_what_moved_and_leaves_out_extensions_a_node_changed_by_itself() {
        let mut v = view();
        v.took_feed(Feed::Activity, Ok(events(true, &[(1, "moved"), (2, "restarted"), (3, "installed")])));
        for _ in 0..6 {
            v.key(key(KeyCode::Tab));
        }
        let lines = drawn(&v);
        assert!(has(&lines, "MB-743  @loupe  Backlog → In progress  Two back buttons"), "{lines:#?}");
        assert!(has(&lines, "@james  installed tuis"), "{lines:#?}");
        assert!(!has(&lines, "rota") && !has(&lines, "extension updated"), "{lines:#?}");
        assert_eq!(v.happened.len(), 2);
    }

    /// MB-968: core leaves a channel an event holds whole (one made, renamed or archived) out of its summaries, and
    /// every post there on the same page named no place.
    #[test]
    fn activity_names_a_channel_only_its_own_event_holds() {
        let mut page = events(true, &[(1, "post")]);
        let made = json!({"channel": page["linked"]["channels"][0].clone()});
        page["events"].as_array_mut().unwrap().push(json!({"id": "evt_2", "channelArchived": made}));
        page["linked"] = json!({});
        let mut v = view();
        v.took_feed(Feed::Activity, Ok(page));
        let what: Vec<_> = v.happened.iter().map(|h| (h.place.as_str(), h.who.as_str(), h.what.as_str())).collect();
        assert_eq!(what, [("#Feedback", "", "archived"), ("#Feedback", "@james", "")]);
    }

    /// pt14nix's pass on nixos (PT-17): "agent updated", "member created", "member updated" and "needs you changed"
    /// named nobody. Each names who or what it's about, or is left out.
    #[test]
    fn activity_names_who_or_what_each_line_is_about_or_leaves_it_out() {
        let linked = json!({"channels": [{"id": "ch_4555", "kind": "KIND_CHANNEL", "name": "Feedback"}],
                            "members": [{"id": "mem_41", "kind": "KIND_AGENT", "handle": "ownerreads", "name": "Owner reads"}]});
        let line = |kind: &str, payload: Value, place: bool| {
            let mut e = json!({"id": "evt_1", "time": "2026-10-31T17:20:00Z"});
            if place {
                e["channel"] = json!({"id": "ch_4555"});
            }
            e[kind] = payload;
            let h = Happened::from(&e, &linked).unwrap_or_default();
            [h.place, h.who, h.what, h.words].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
        };
        let joined = json!({"member": {"id": "mem_40"}, "now": {"id": "mem_40", "handle": "pt14nix"}});
        assert_eq!(line("memberCreated", joined, false), "@pt14nix joined");
        let cairn = json!({"member": {"id": "mem_9"}, "now": {"id": "mem_9", "handle": "cairn", "name": "Cairn"}});
        assert_eq!(line("memberUpdated", cairn, false), "@cairn profile changed");
        // taken away: no longer listed, its handle from the answer's `linked`
        assert_eq!(line("memberUpdated", json!({"member": {"id": "mem_41"}}), false), "@ownerreads left");
        let agent = json!({"agent": {"id": "mem_7", "handle": "loupe", "name": "Loupe", "resident": true}});
        assert_eq!(line("agentUpdated", agent, false), "@loupe settings changed");
        let project = json!({"project": {"key": "SGTM", "work": {"title": "How-to shorts"}}, "projects": []});
        assert_eq!(line("projectArchived", project, false), "SGTM archived How-to shorts");
        let mac = json!({"channel": {"id": "ch_9100", "kind": "KIND_CHANNEL", "name": "Mac build"}});
        assert_eq!(line("channelArchived", mac.clone(), true), "#Mac build archived");
        assert_eq!(line("channelUpdated", mac, true), "#Mac build changed");
        assert_eq!(line("channelUpdated", json!({}), true), "", "not one you see");
        // where it happened names it
        assert_eq!(line("postDeleted", json!({"post": {"id": "post_9"}}), true), "#Feedback post deleted");
        // nobody and nowhere: left out
        assert_eq!(line("memberUpdated", json!({"member": {"id": "mem_99"}}), false), "");
        assert_eq!(line("needsYouChanged", json!({"items": [{"kind": "KIND_DECISION"}], "records": []}), false), "");
        assert_eq!(line("approvalCreated", json!({"approval": {"id": "appr_1"}}), false), "");
        // and the Needs feed's own signal isn't asked for at all
        assert!(NOISE.contains(&"needs_you_changed"));
        let mut v = view();
        let mut page = events(true, &[(1, "post"), (2, "member")]);
        let needs = json!({"id": "evt_3", "time": "2026-10-30T10:45:00Z", "needsYouChanged": {"items": []}});
        page["events"].as_array_mut().unwrap().push(needs);
        v.took_feed(Feed::Activity, Ok(page));
        assert_eq!(v.happened.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["evt_2", "evt_1"]);
    }

    /// EXT-283 (James): columns that line up, a long name cut, a channel's colour its own, and no Markdown marks.
    #[test]
    fn activity_lines_up_in_columns_with_a_colour_a_channel() {
        let said_in = |place: &str, who: &str, words: &str| Happened {
            at: Some("2026-12-31T05:59:00Z".into()),
            place: place.into(),
            who: who.into(),
            words: said(words),
            ..Default::default()
        };
        let all = [
            said_in("#Extensions General", "@patchbay", "**Done:** see [the plan](https://x.dev/p) and `make`"),
            said_in("#Bug reports", "@a-very-long-agent-name", "ok"),
            said_in("#Extensions General", "@james", "go"),
        ];
        let channels = ["#Extensions General".to_string(), "#Bug reports".to_string()];
        for width in [40, 78, 200] {
            let lines = happened_lines(&all, &channels, width);
            let at: Vec<usize> = lines.iter().map(|l| l.spans[..3].iter().map(Span::width).sum()).collect();
            assert!(at.iter().all(|a| *a == at[0]), "{width}: {at:?}");
            assert_eq!(lines[0].spans[1].style, lines[2].spans[1].style);
            assert_ne!(lines[0].spans[1].style, lines[1].spans[1].style);
            assert!(lines[1].spans[2].content.contains('…'), "{width}: {:?}", lines[1]);
        }
        assert_eq!(all[0].words, "Done: see the plan and make");
        assert_eq!(place_colour("EXT-283", &channels), Color::Gray);
    }

    #[test]
    fn projects_list_their_work_in_review_then_in_progress() {
        let task = |r: &str, project: &str, state: &str, cat: &str, updated: &str| {
            json!({"ref": r, "project": {"id": "project_1", "name": project}, "work": {"title": format!("{r}'s title"),
                   "state": {"name": state, "category": cat}, "owner": {"id": "mem_1", "name": "pm-cli"}, "updatedAt": updated}})
        };
        let answer = json!({
            "projects": [{"key": "PT", "work": {"title": "Pointman Terminal"}}, {"key": "MB", "work": {"title": "Message Board"}}],
            "tasks": [
                task("PT-6", "PT", "In progress", "CATEGORY_ACTIVE", "2026-10-30T12:00:00Z"),
                task("PT-13", "PT", "In review", "CATEGORY_REVIEW", "2026-10-30T11:00:00Z"),
                task("PT-14", "PT", "In progress", "CATEGORY_ACTIVE", "2026-10-30T12:05:00Z"),
                task("MB-713", "MB", "In progress", "CATEGORY_ACTIVE", "2026-10-30T09:00:00Z"),
            ],
        });
        let mut v = view();
        v.took_feed(Feed::Projects, Ok(answer));
        for _ in 0..5 {
            v.key(key(KeyCode::Tab));
        }
        assert_eq!(v.screen(), Screen::Projects);
        let lines = drawn(&v);
        let at = |h: &str| lines.iter().position(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
        assert!(
            has(&lines, "Projects · 2 with work open")
                && at("PT       3  Pointman Terminal") < at("MB       1  Message")
        );
        assert!(has(&lines, "2 in progress · 1 in review"), "{lines:#?}");
        assert!(at("PT-13") < at("PT-14") && at("PT-14") < at("PT-6 "), "review first, then the latest: {lines:#?}");
        v.key(key(KeyCode::Char('j')));
        assert!(has(&drawn(&v), "MB-713"));
    }

    /// Shipwright's rule ([28142]): each of core's reads only while a screen shows it.
    #[test]
    fn each_feed_is_asked_only_on_its_screens() {
        let on = |feed: Feed| SCREENS.map(|s| feed.on(s));
        assert_eq!(on(Feed::Runs), [true, true, true, true, false, false, false, false]);
        assert_eq!(on(Feed::Needs), [true, false, false, false, true, false, false, false]);
        assert_eq!(on(Feed::Activity), [true, false, false, false, false, false, true, false]);
        assert_eq!(on(Feed::Projects), [false, false, false, false, false, true, false, false]);
        assert_eq!(took(Some("2026-10-30T10:00:00Z"), Some("2026-10-30T12:05:00Z"), 0), "2 h 5 min");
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
            {"agent": {"id": "mem_9", "name": "cairn"}, "pane": "cairn-k2", "state": "idle", "since": 1793170000.0,
             "state_since": 1793172400.0},
            {"pane": "w2V-p1", "state": "idle"},
            {"agent": {"id": "mem_7", "name": "loupe"}, "pane": "loupe-mvr8", "state": "working", "since": 1793171000.0,
             "state_since": 1793173000.0},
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
        // the time beside a state is when that state began, as on Agents and Machines (cairn's review, PT-14)
        let (began, idle) = (since(Some(1793170000.0)), since(Some(1793172400.0)));
        let cairn = &lines[at("@cairn")];
        assert!(cairn.contains(&idle) && !cairn.contains(&began), "{cairn}");
        assert!(has(&lines, &format!("working since {}", since(Some(1793173000.0)))), "{lines:#?}");
        assert!(has(&lines, &format!("Its session began at {}.", since(Some(1793171000.0)))), "{lines:#?}");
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
        let mut v = View::new("mac-m4", None);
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
        // of every agent, the quiet one too (cairn's review, PT-14: "of" the five shown read as all of them)
        assert!(has(&drawn(&v), "Agents · 2/6 running · 1 quiet"), "the overview's box");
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
        assert!(
            has(&lines, "+1 quiet · a shows all") && has(&lines, "Agents · 2/6 running · 1 quiet"),
            "{lines:#?}"
        );
        // the fold line isn't one to pick: j stops at the last agent
        for _ in 0..9 {
            v.key(key(KeyCode::Char('j')));
        }
        assert_eq!(v.rows()[v.picked].handle, "editor");
        v.key(key(KeyCode::Char('a')));
        let lines = drawn(&v);
        assert!(has(&lines, "@agentgone") && has(&lines, "1 quiet shown · a folds them"), "{lines:#?}");
        assert!(has(&lines, "Agents · 2/6 running · 1 quiet"), "the same agents, shown or folded");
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

    /// Cairn, thread 4555 [28759]: a running agent with no session showed ListAvailable's last active (`running 01:32`
    /// for a run from 03:52), which a run starting doesn't move. It says when its run began, once the runs are read.
    #[test]
    fn a_running_agent_says_when_its_run_began() {
        let mut v = view();
        let mut b = board();
        b["available"][1]["lastActiveAt"] = json!("2026-10-29T17:32:00Z");
        v.took(Ok(b), "10:38");
        let now = (v.clock)();
        let at = |t: &str| day_or_time(epoch(t).unwrap(), now);
        let macnet = |v: &View| drawn(v).into_iter().find(|l| l.contains("@macnet")).unwrap_or_default();
        assert!(macnet(&v).contains(&format!("running  {}", at("2026-10-29T17:32:00Z"))), "before the runs");
        v.took_feed(Feed::Runs, Ok(runs()));
        let line = macnet(&v);
        assert!(line.contains(&format!("running  {}", at("2026-10-30T10:20:00Z"))), "{line}");
        v.key(key(KeyCode::Tab));
        for _ in 0..20 {
            let i = v.rows().iter().position(|r| r.handle == "macnet").unwrap();
            if v.picked == i {
                break;
            }
            v.key(key(KeyCode::Char(if v.picked < i { 'j' } else { 'k' })));
        }
        let lines = drawn_at(&v, 200, 40);
        assert!(has(&lines, &format!("Running since {} on mac-m4", at("2026-10-30T10:20:00Z"))), "{lines:#?}");
    }

    /// pt14nix's pass on nixos (PT-17): Agents said 13 running while Runs said 8 at work. Core's presence stays a few
    /// minutes after a run ends and lags one starting: once the runs are read, an agent with no session is running
    /// when it's in one, so the two agree.
    #[test]
    fn agents_run_as_the_runs_feed_says_once_its_read() {
        let mut v = view();
        let mut b = board();
        // @editor's run ended at 10:34, and presence still says it's at work
        b["available"][2]["status"] = json!("STATUS_WORKING");
        v.took(Ok(b), "10:38");
        let title = |v: &View| drawn(v).into_iter().find(|l| l.contains("Agents · ")).unwrap_or_default();
        assert!(title(&v).contains("Agents · 3/6 running"), "before the runs, presence: {}", title(&v));
        // @airsetup's run began, and presence hasn't caught up; @loupe's session is at work in its run
        let mut runs = runs();
        let run = |id: &str, agent: &str| {
            json!({"id": id, "agent": {"id": "mem_1", "name": agent}, "state": "STATE_RUNNING",
                   "channel": {"id": "ch_5", "name": "board-eng"}, "startedAt": "2026-10-30T10:39:00Z"})
        };
        for r in [run("run_4", "airsetup"), run("run_5", "loupe")] {
            runs["active"].as_array_mut().unwrap().push(r.clone());
            runs["recent"].as_array_mut().unwrap().insert(0, r);
        }
        v.took_feed(Feed::Runs, Ok(runs));
        let lines = drawn(&v);
        assert!(has(&lines, "Runs · 3 at work") && title(&v).contains("Agents · 3/6 running"), "{lines:#?}");
        v.key(key(KeyCode::Tab));
        // the list's half of the line: its handle, then the word
        let word = |v: &View, h: &str| {
            let lines = drawn(v);
            let line = lines.iter().find(|l| l.contains(h)).unwrap_or_else(|| panic!("{h}: {lines:#?}"));
            line.chars().take(45).collect::<String>().split_whitespace().nth(1).unwrap_or("").to_string()
        };
        let words = ["@loupe", "@macnet", "@airsetup", "@editor"].map(|h| word(&v, h));
        assert_eq!(words, ["working", "running", "running", "wakes"]);
        // a failed ask keeps what the runs said
        v.took_feed(Feed::Runs, Err("server: too slow".into()));
        assert_eq!(word(&v, "@editor"), "wakes");
        assert!(title(&v).contains("Agents · 3/6 running"), "{}", title(&v));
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
        assert!(
            at("w2V-p1") < at("@macnet")
                && at("@macnet") < at("@editor")
                && at("@editor") < at("+1 quiet · a shows all")
        );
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

    /// cairn's review at 80×24 (PT-14): Chat cut "no session" to a lone "n", and the Agents box its quiet count.
    #[test]
    fn at_80_columns_chat_leaves_out_what_doesnt_fit_and_the_agents_title_is_whole() {
        let mut v = view();
        v.took(Ok(board()), "10:38");
        v.took_local(Ok(local()));
        v.key(key(KeyCode::Tab));
        let lines = drawn_at(&v, 80, 24);
        assert!(has(&lines, "Agents · 2/6 running · 1 quiet "), "{lines:#?}");
        assert!(lines.iter().any(|l| l.contains("@macnet") && l.contains("mac-m4")), "{lines:#?}");
        v.key(key(KeyCode::Tab));
        let lines = drawn_at(&v, 80, 24);
        assert!(has(&lines, "@macnet") && !has(&lines, " n│") && !has(&lines, "no session"), "{lines:#?}");
        // wide enough, it says so
        assert!(has(&drawn_at(&v, 100, 30), "no session"));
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
        // the machines come first when it opens: the agents are still to come, not none
        let (mut v, mut first) = (view(), nodes());
        first["asking"] = json!(true);
        v.took(Ok(first), "10:38");
        let lines = drawn(&v);
        assert!(has(&lines, "● mac-m4") && lines[29].contains("asking for the agents…"), "{lines:#?}");
    }

    #[test]
    fn times_read_as_today_or_their_day() {
        let t = epoch("2026-10-28T12:00:00Z").unwrap();
        assert_eq!(day_or_time(t, t + 60), hhmm(t));
        let then = day_or_time(t, t + 3 * 86_400);
        assert!(then.ends_with(" Oct") && !then.contains(':'), "{then}");
        // with its time: once today (PT-17)
        assert_eq!(day_and_time(t, t + 60), hhmm(t));
        assert_eq!(day_and_time(t, t + 3 * 86_400), format!("{then}, {}", hhmm(t)));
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
