//! The board's data, behind one trait. The app asks `Board` for what it draws; it never knows where it came from.
//!
//! `FixtureBoard` is today's: a made-up workspace around the real posts of two threads (fixtures/). The live one is
//! vel29-client's `pointman_client::Client` (`Client::new`, `call(method, req)`, `events(since)`, types as
//! `pointman_types::pb`) behind this same trait: its methods read a cache that a background task fills with
//! `call("ListChannels"…)`, `call("ListThreads"…)`, `call("ListPosts"…)` and keeps current from `events(since)`,
//! and `refresh()` asks it to reload. Every method is sync and cheap for that reason: a view never waits.
//! The types are the API's own (`pointman_types::pb`), so nothing is translated on the way in.

use serde_json::{Value, json};

/// std's `eprintln!`, but a line that can't be written (a full disk: stderr is next.log) is lost, not a panic: that
/// panic ended the thread that logged (EXT-278).
#[macro_export]
macro_rules! eprintln {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        let _ = std::writeln!(std::io::stderr(), $($line)*);
    }};
}

/// The API's own types (crates/pointman-types: buffa's code for proto/pointman/v1).
pub use pointman_types as types;
pub use pointman_types::pb;
pub use pb::{Channel, Command, Device, Epic, Extension, Group, Linked, ListPostsResponse, Machine, Member, Node, Pane, Post, PostActivity, Project, Sprint, StatusLine, Task, Terminal};
/// The flatter board (docs/dev/flatter-board.md): what Next's own names call a thread is core's channel, and a side
/// thread is core's thread, until the names follow (VEL-186). Nothing a person reads or a call sends says so.
pub type Thread = Channel;
/// a post's thread, as its row shows it (`PostActivity.thread`)
pub type SideThread = pb::Thread;
pub use pb::{ChannelFile as ThreadFile, ListChannelFilesResponse as ListThreadFilesResponse};

mod settings_fixture;
pub use settings_fixture::{FixtureWorkspace, TRACES_NOT_YOURS, TRACES_REFUSED, secrets as fixture_secrets, vault as fixture_vault};
pub use pb::{GetWorkflowResponse, Workflow, WorkflowEvent, WorkflowGraph, WorkflowLayout, WorkflowRun, WorkflowSchema};

mod workflows;
pub use pb::{CreateNoteRequest, File, FilePost, FileSummary, FileVersion, Folder, Note, Rendition};

pub mod arranged;
/// VEL-145: who's in a thread, and the runs and lines at work in it, as the Mac's thread view shows them
pub mod at_work;
pub mod awake;
pub mod config_writes;
pub use config_writes::{CONFIG_CONFLICT, CONFIG_REFUSED};
pub mod controlled;
pub mod create;
/// VEL-103: what an extension needs from a person, from each node's report (its credential forms)
pub mod ext_forms;
pub mod extensions;
pub mod machine_pick;
pub mod marketplace;
pub mod file_writes;
pub mod files;
pub mod machines;
pub mod mcp_writes;
/// Inbox and Needs you item by item, banners and the Dock's badge (VEL-82)
pub mod notify;

pub mod page_pane;
pub mod pane_input;
pub mod pins;
pub mod post_copy;
pub mod post_tasks;
pub mod posts;
pub mod reactions;
pub mod search;
// dd-chips (VEL-102): secrets' pointers in posts, and their chips
pub mod secrets;
pub mod profiles;
pub mod project_channels;
pub mod project_writes;
pub mod followed;
pub mod sidebar_groups;
pub mod task_close;
pub mod task_writes;
pub mod tasks;
pub mod terminal_stream;
pub mod thread_writes;
pub mod video_feed;
pub mod today;
pub mod trace_pages;
pub mod workflow_writes;
pub mod writes;
/// dd-files: a secret stored from the app (VaultWrite)
pub mod vault;
// dd-files
pub mod uploads;
pub use uploads::UploadState;
// dd-calls (VEL-109): calls, their panes' rooms and feeds, and the fixture's
pub mod call_room;
pub mod calls;
pub mod calls_fixture;
// ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
pub mod account;
pub mod agents_writes;
/// VEL-105 step 6b: an agent's settings, notes and extensions on its profile
pub mod agent_profiles;
pub mod approvals;
// ---- end of step 1
//
// ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
pub mod security;
// ---- end of step 3
//
// ---- VEL-105 step 5b, dd-termapp: Settings › Terminals › Open terminals in
pub mod terminal_apps;
pub use terminal_apps::TerminalApp;
// ---- end of step 5b
//
// ---- VEL-105 step 7, dd-machines (dd/settings-machines): Machines' Fix
pub mod health_fix;
// ---- end of step 7
pub use call_room::{CallFeed, CallPane, FeedNow, MakeFeed};
pub use calls::CallStore;
pub use page_pane::PageFile;
pub use pane_input::{PaneAnswer, PaneInput, WAITS, pane_closed};
// dd-panes (VEL-103): a screen pane's Mac controlled from here
pub mod pane_control;
pub use pane_control::{PaneControl, RemoteEvent};
pub use terminal_stream::{DriverMode, TermDriver, TermFrame, TermInput, TerminalStream};
pub use video_feed::{VideoFeed, VideoHint, VideoPhase, VideoPicture};
pub use today::TodayAnswer;
pub use search::{SEARCH_LIMIT, SearchFile, SearchPost, SearchResults, SearchTask, SearchThread};
pub use pins::Pin;
pub use mcp_writes::McpDraft;
pub use file_writes::{DELETE_REFUSED, REQUEST_REFUSED, SHARE_REFUSED};
pub use task_writes::{PlanEnd, Ymd};

/// What the sidebar's badges say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    /// Today's "waiting on you"
    pub today_waiting: u32,
    pub needs_you: u32,
    pub inbox_unread: u32,
}

/// Where you're signed in, and how it keeps up: Settings › Account's Board row and Advanced › Connection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connection {
    /// the board's address: https://pointman.ai
    pub board: String,
    /// live updates on the stream; false: polling
    pub live: bool,
    /// core's version, once it has said
    pub core_version: Option<String>,
}

/// A thread's newest post as its row in the thread list says it (Swift's `LastPost`: ListThreads'
/// `linked.posts[thread.last_post]` and `linked.members`): "James: looks good".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastPost {
    /// who wrote it, by handle (the row says "You" for yours)
    pub author: String,
    /// their name, else their handle
    pub author_name: String,
    /// the first line of its words, cut at [`PREVIEW_CHARS`]
    pub preview: String,
    /// when it was posted, in seconds
    pub at: i64,
}

/// How far a list has got: still coming, here, or failed (why in core's words; `offline`: core couldn't be reached,
/// not a refusal). A failed list keeps showing what it had before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListLoad {
    Loading,
    Loaded,
    Failed { why: String, offline: bool },
}

/// The most a [`LastPost`]'s preview holds.
pub const PREVIEW_CHARS: usize = 120;

/// A post's words as a row previews them: their first line with words on it, trimmed, at most [`PREVIEW_CHARS`].
pub fn preview_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    line.chars().take(PREVIEW_CHARS).collect::<String>().trim_end().to_string()
}

/// What views hold: one board, shared on the main thread.
pub type SharedBoard = std::rc::Rc<std::cell::RefCell<dyn Board>>;

/// The fixture with `thread` (the Planning thread) at `n` posts: the latency bench's board.
pub fn bench_fixture(n: usize) -> SharedBoard {
    let mut b = FixtureBoard::new();
    b.inflate("ch_28818", n);
    std::rc::Rc::new(std::cell::RefCell::new(b))
}

pub fn fixture() -> SharedBoard {
    let mode = FixtureMode::from_env(std::env::var("POINTMAN_NEXT_FIXTURE").ok().as_deref());
    let terminals = TerminalsLook::from_env(std::env::var("POINTMAN_NEXT_TERMINALS").ok().as_deref());
    let b = FixtureBoard::new().with_mode(mode).with_terminals(terminals);
    let b = if std::env::var("POINTMAN_NEXT_SIGN_INS").is_ok_and(|v| v == "1") { b.with_sign_ins() } else { b };
    let b = if std::env::var("POINTMAN_NEXT_COMMAND_CARDS").is_ok_and(|v| v == "1") { b.with_command_cards() } else { b };
    let b = match std::env::var("POINTMAN_NEXT_SPAWNS").ok().and_then(|v| v.parse().ok()) {
        Some(n) => b.with_spawns(n),
        None => b,
    };
    let b = match std::env::var("POINTMAN_NEXT_PAGE_MESSAGES").ok().and_then(|v| v.parse().ok()) {
        Some(n) => b.with_page_messages(n),
        None => b,
    };
    std::rc::Rc::new(std::cell::RefCell::new(b))
}

/// A board with nothing on it, for an app that has none yet (MB-1230).
pub fn empty_fixture() -> SharedBoard {
    std::rc::Rc::new(std::cell::RefCell::new(FixtureBoard::new().with_mode(FixtureMode::Empty)))
}

/// What `POINTMAN_NEXT_TERMINALS` makes of the fixture, for stills of Open a terminal: `shells`: no terminal open, so only
/// the machines' new shells. With no rows (no terminals and no machines' nodes), the load as named: `loading`: still
/// coming; `none`: loaded, no machine has a node; `failed`: core refused (with Retry). Unset or anything else: the
/// fixture's terminals and nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerminalsLook {
    #[default]
    Listed,
    Shells,
    Loading,
    None,
    Failed,
}

impl TerminalsLook {
    pub fn from_env(value: Option<&str>) -> TerminalsLook {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("shells") => TerminalsLook::Shells,
            Some("loading") => TerminalsLook::Loading,
            Some("none") => TerminalsLook::None,
            Some("failed") => TerminalsLook::Failed,
            _ => TerminalsLook::Listed,
        }
    }
}

/// What `POINTMAN_NEXT_FIXTURE` makes of the fixture, for stills of a screen's empty and loading looks: only its data,
/// nothing live. `empty`: no pins, every Today section empty (no cards, todos or results), no projects, no channel with
/// a thread. `loading`: Today, your todos' days, pins and Machines' status never read. Anything else (`sample`): the
/// fixture as it is. Unset, the app doesn't open it at all (next-live's `open_from_settings`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FixtureMode {
    #[default]
    Full,
    Empty,
    Loading,
}

impl FixtureMode {
    pub fn from_env(value: Option<&str>) -> FixtureMode {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("empty") => FixtureMode::Empty,
            Some("loading") => FixtureMode::Loading,
            _ => FixtureMode::Full,
        }
    }
}

/// The fixture, changed first: a test's own settings (`links_open`…).
pub fn fixture_with(f: impl FnOnce(&mut FixtureBoard)) -> SharedBoard {
    let mut b = FixtureBoard::new();
    f(&mut b);
    std::rc::Rc::new(std::cell::RefCell::new(b))
}

/// A file on a reply (picked, dropped or pasted): what the board needs to upload it.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub bytes: usize,
    /// where its bytes are, read when it's sent
    pub source: Source,
}

/// Where an attachment's bytes come from: a file on disk (dropped, pasted or picked; read at send), or bytes in hand
/// (a pasted image).
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Path(std::path::PathBuf),
    Bytes(std::sync::Arc<[u8]>),
}

impl Attachment {
    /// its bytes, now: a file read from disk (it may have gone since it was attached)
    pub fn read(&self) -> Result<Vec<u8>, String> {
        match &self.source {
            Source::Bytes(b) => Ok(b.to_vec()),
            Source::Path(p) => std::fs::read(p).map_err(|e| format!("couldn't read {}: {}", self.name, io_reason(&e))),
        }
    }
}

/// an IO error in a few plain words
pub fn io_reason(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => "it's gone".into(),
        K::PermissionDenied => "no permission to read it".into(),
        _ => e.to_string(),
    }
}

/// Why a reply didn't go: shown under the box, which keeps the words and files.
#[derive(Clone, Debug, PartialEq)]
pub struct SendError(pub String);

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

const COMMANDS: &str = include_str!("../fixtures/commands.json");

/// core's commands as docs/dev/commands.json has them (a few): what "/" offers until a board asks core's own
pub fn fixture_commands() -> Vec<Command> {
    serde_json::from_str::<pb::ListCommandsResponse>(COMMANDS).expect("commands the API's types read").commands
}

/// One thing that can come next in a slash command's arguments: a verb, a choice, or a flag, and what it's for.
#[derive(Clone, Debug, PartialEq)]
pub struct ArgChoice {
    pub value: String,
    /// a verb's summary, the argument's hint, or its name
    pub hint: String,
}

/// The commands core runs for you only, never posting (MB-224: /member, /token, /machine, /pair): core marks them
/// `private`, and these are, too, before its list has come. `/secrets share` posts its chip, so it isn't one.
pub const PRIVATE_COMMANDS: [&str; 4] = ["member", "token", "machine", "pair"];

/// The private command a reply's text is (its name), or None to post it as usual.
pub fn private_command(text: &str, commands: &[Command]) -> Option<String> {
    let t = text.trim();
    let mut words = t.strip_prefix('/')?.split_whitespace().map(str::to_lowercase);
    let word = words.next()?;
    // /secrets' own verbs (list, get, update, revoke…) are run as well: core refuses them as posts, taking only its
    // `add` and `share` that way (VEL-129)
    let secrets = word == "secrets" && words.next().is_some_and(|verb| verb != "add" && verb != "share");
    let private = secrets || commands.iter().find(|c| c.name == word).is_some_and(|c| c.private) || PRIVATE_COMMANDS.contains(&word.as_str());
    private.then_some(word)
}

/// What can be typed next after `/command `, `typed` being the rest of the line so far (its last word the one being
/// typed), as the Mac's `CommandInput` reads it (ios/MessageBoard/Support/Commands.swift): the command's verbs first;
/// then the choices of the argument being typed (for an earlier argument's value, when they depend on it: a machine's
/// folders), or of the flag just typed (`--profile`); and after the first argument, the flags not given yet. Each starts
/// with what's typed of the word, and the word as typed already isn't offered again. Past an argument that takes the
/// rest of the line there's nothing to offer.
pub fn command_args_of(commands: &[Command], command: &str, typed: &str) -> Vec<ArgChoice> {
    use std::collections::HashMap;
    let Some(cmd) = commands.iter().find(|c| c.name.eq_ignore_ascii_case(command)) else { return vec![] };
    let words: Vec<&str> = typed.split(' ').collect();
    let partial = words.last().copied().unwrap_or("").to_lowercase();
    let done: Vec<&str> = words[..words.len() - 1].iter().copied().filter(|w| !w.is_empty()).collect();
    let fits = |v: &str| v.to_lowercase().starts_with(&partial) && v.to_lowercase() != partial;
    let hint = |a: &pb::command::Arg| a.hint.clone().unwrap_or_else(|| a.name.clone());
    let choices = |a: &pb::command::Arg, earlier: &HashMap<String, String>| -> Vec<ArgChoice> {
        let by = a.choices_by.as_option().and_then(|by| earlier.get(&by.arg).and_then(|v| by.values.get(v))).map(|c| c.values.clone());
        by.unwrap_or_else(|| a.choices.clone()).into_iter().filter(|v| fits(v)).map(|value| ArgChoice { value, hint: hint(a) }).collect()
    };
    if !cmd.verbs.is_empty() && done.is_empty() {
        return cmd.verbs.iter().filter(|v| fits(&v.name)).map(|v| ArgChoice { value: v.name.clone(), hint: v.summary.clone() }).collect();
    }
    let verb = if cmd.verbs.is_empty() { None } else { done.first().copied() };
    // an extension's arguments come only after their verbs
    let args: Vec<&pb::command::Arg> = cmd
        .args
        .iter()
        .filter(|a| a.verbs.is_empty() || verb.is_some_and(|v| a.verbs.iter().any(|x| x.eq_ignore_ascii_case(v))))
        .collect();
    let flag_of = |w: &str| args.iter().copied().find(|a| a.flag.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(w)));
    // the words given, flags and their values taken out
    let (mut given, mut flagged, mut earlier) = (vec![], vec![], HashMap::new());
    let mut i = 0;
    while i < done.len() {
        if let Some(a) = flag_of(done[i]) {
            if i + 1 == done.len() {
                return choices(a, &earlier); // the word being typed is the flag's value
            }
            flagged.push(a.name.clone());
            earlier.insert(a.name.clone(), done[i + 1].to_string());
            i += 2;
            continue;
        }
        given.push(done[i]);
        i += 1;
    }
    let positional: Vec<&pb::command::Arg> = args.iter().copied().filter(|a| a.flag.is_none()).collect();
    // the verb is the first word: one of the arguments when its choices are the verbs, else apart from them
    let verb_arg = positional.first().is_some_and(|a| cmd.verbs.iter().all(|v| a.choices.iter().any(|c| c.eq_ignore_ascii_case(&v.name))));
    let skip = usize::from(verb.is_some() && !verb_arg);
    let given = &given[skip.min(given.len())..];
    for (a, w) in positional.iter().zip(given) {
        earlier.insert(a.name.clone(), w.to_string());
    }
    let at = given.len();
    if positional.iter().position(|a| a.rest).is_some_and(|r| at > r) {
        return vec![];
    }
    let mut out = positional.get(at).map(|a| choices(a, &earlier)).unwrap_or_default();
    if at > 0 || positional.is_empty() {
        for a in args.iter().filter(|a| !flagged.contains(&a.name)) {
            if let Some(f) = a.flag.as_deref().filter(|f| fits(f)) {
                out.push(ArgChoice { value: f.to_string(), hint: hint(a) });
            }
        }
    }
    out
}

/// A reply as the box sends it: its words, who it answers, and its files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outgoing {
    pub text: String,
    /// the post it answers in the thread itself (its quote shows above)
    pub reply_to: Option<String>,
    /// the post whose thread it goes in (core's `in_thread`); none: the channel itself
    pub in_thread: Option<String>,
    /// with `in_thread`: shown in the channel too
    pub also_in_channel: bool,
    pub files: Vec<Attachment>,
}

/// Where a web link you tap opens: your setting `app.links.open` (settings/app.toml; the Mac's "Open web links in").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinksOpen {
    /// in the app, a page beside the thread: app.toml's default
    #[default]
    Pane,
    /// in your default browser
    Browser,
}

/// its key in GetConfig's values
pub const LINKS_KEY: &str = "app.links.open";
/// your Today's sections, in order (GetConfig's `app.today.sections`)
pub const TODAY_KEY: &str = "app.today.sections";
/// whether this Mac checks for a newer build by itself (settings/app.toml; MB-548): Pointman for Mac's, and Next's
pub const MAC_UPDATES_KEY: &str = "app.mac.updates";
/// your keys: `app.keys.<id>` is an action's keys, a list ([]: none), as the Swift app keeps them (Keys.swift)
pub const KEYS_PREFIX: &str = "app.keys.";
/// EXT-190: an extension's own settings among yours, `app.ext.<extension>.<key>`: its Settings page writes them, and
/// what it drives reads them (ambient's movie, the app's backdrop.rs).
pub const EXT_PREFIX: &str = "app.ext.";
/// Today's sections when you haven't said (TodayPage.defaultOrder)
pub const TODAY_DEFAULT: [&str; 4] = ["rings", "needs_you", "todos", "done"];

/// `app.today.sections` as GetConfig gives it: its words in order; not a list (or not set), the default (AppConfig.swift)
pub fn today_from_config(v: Option<&Value>) -> Vec<String> {
    match v.and_then(|v| v.as_array()) {
        Some(list) => list.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        None => TODAY_DEFAULT.iter().map(|s| s.to_string()).collect(),
    }
}

/// your sidebar's items, in your order (GetConfig's `app.sidebar.items`; SidebarLayout.swift's `itemsKey`)
pub const SIDEBAR_KEY: &str = "app.sidebar.items";
/// the sidebar's items when you haven't said (SidebarLayout.defaultItems)
pub const SIDEBAR_DEFAULT: [&str; 6] = ["today", "needs_you", "extensions", "pinned", "workflows", "board"];

/// `app.sidebar.items` as GetConfig gives it: its words in order, each once; not a list (or not set), the default
/// (SidebarLayout.init). Which words the sidebar knows is the app's to say: an unknown one is kept here and skipped there.
pub fn sidebar_from_config(v: Option<&Value>) -> Vec<String> {
    match v.and_then(|v| v.as_array()) {
        Some(list) => {
            let mut seen = std::collections::HashSet::new();
            list.iter().filter_map(Value::as_str).filter(|w| seen.insert(*w)).map(str::to_string).collect()
        }
        None => SIDEBAR_DEFAULT.iter().map(|s| s.to_string()).collect(),
    }
}

impl LinksOpen {
    /// GetConfig's value for `app.links.open`; another word, or none, is the default, as AppConfig.swift reads it
    pub fn from_config(v: Option<&str>) -> LinksOpen {
        match v {
            Some("browser") => LinksOpen::Browser,
            _ => LinksOpen::Pane,
        }
    }
}

/// What a terminal pane does when its shell exits or its agent's session ends: your `app.panes.terminal.on_exit`
/// (AppConfig.OnExit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnExit {
    /// its panel closes (the window's last panel goes back to What goes here?): app.toml's default
    #[default]
    Close,
    /// it goes back to Open a terminal, with no line to open the same one again
    Retry,
}

impl OnExit {
    /// GetConfig's word; another, or none, is the default, as AppConfig.swift reads it
    pub fn from_config(v: Option<&str>) -> OnExit {
        match v {
            Some("retry") => OnExit::Retry,
            _ => OnExit::Close,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            OnExit::Close => "close",
            OnExit::Retry => "retry",
        }
    }
}

/// `app.panes.terminal.on_exit`, `.theme` and `.opacity` in GetConfig's values
pub const TERMINAL_ON_EXIT_KEY: &str = "app.panes.terminal.on_exit";
pub const TERMINAL_THEME_KEY: &str = "app.panes.terminal.theme";
pub const TERMINAL_OPACITY_KEY: &str = "app.panes.terminal.opacity";
/// a terminal in the colours of the theme showing (AppConfig.automaticTerminal)
pub const TERMINAL_THEME_AUTO: &str = "auto";
/// the most see-through a pane goes, so it's never gone (AppConfig.leastOpacity)
pub const LEAST_OPACITY: f64 = 0.1;

/// Your terminal panes' settings (Settings › Terminals › Terminal panes; PaneSettings.swift's TerminalSettingsSection),
/// as AppConfig.swift reads them: kept in core, the same on each of your devices.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalConfig {
    pub on_exit: OnExit,
    /// "auto" (the theme showing's terminal colours), or the id of the theme whose colours it has
    pub theme: String,
    /// its background, 0.1 to 1 (1: solid)
    pub opacity: f64,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        TerminalConfig { on_exit: OnExit::Close, theme: TERMINAL_THEME_AUTO.into(), opacity: 1. }
    }
}

impl TerminalConfig {
    /// From GetConfig's values (`app.panes.terminal.*`): each one not set, or not of its kind, is its default; an
    /// opacity is kept to 0.1–1; an empty theme is "auto".
    pub fn from_config(values: &serde_json::Map<String, Value>) -> TerminalConfig {
        let opacity = values.get(TERMINAL_OPACITY_KEY).and_then(Value::as_f64).filter(|v| v.is_finite());
        TerminalConfig {
            on_exit: OnExit::from_config(values.get(TERMINAL_ON_EXIT_KEY).and_then(Value::as_str)),
            theme: values
                .get(TERMINAL_THEME_KEY)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .unwrap_or(TERMINAL_THEME_AUTO)
                .to_string(),
            opacity: opacity.map_or(1., |v| v.clamp(LEAST_OPACITY, 1.)),
        }
    }
}

/// `app.panes.bar`, `app.panes.opacity`, `app.panes.blur` and `app.vignette` in GetConfig's values
pub const PANES_BAR_KEY: &str = "app.panes.bar";
pub const PANES_OPACITY_KEY: &str = "app.panes.opacity";
pub const PANES_BLUR_KEY: &str = "app.panes.blur";
pub const VIGNETTE_KEY: &str = "app.vignette";
/// `app.keyboard_hints`: the bar of the keys that work now (MB-1242)
pub const HINTS_KEY: &str = "app.keyboard_hints";

/// A panel's bar, its title and buttons, with several panels on screen: your `app.panes.bar` (AppConfig.Bar).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaneBar {
    /// on top, the panel under it
    Always,
    /// over the panel's top while the pointer's near it: app.toml's default
    #[default]
    Hover,
    /// none: the keys split, move and close
    Hidden,
}

impl PaneBar {
    /// The choices, in the Mac's order (PaneSettings.swift's picker): Always, On hover, Hidden.
    pub const ALL: [PaneBar; 3] = [PaneBar::Always, PaneBar::Hover, PaneBar::Hidden];

    /// GetConfig's word; another, or none, is the default, as AppConfig.swift reads it
    pub fn from_config(v: Option<&str>) -> PaneBar {
        match v {
            Some("always") => PaneBar::Always,
            Some("hidden") => PaneBar::Hidden,
            _ => PaneBar::Hover,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            PaneBar::Always => "always",
            PaneBar::Hover => "hover",
            PaneBar::Hidden => "hidden",
        }
    }
}

/// How the window looks by your settings kept in core (Settings › Appearance; AppConfig.swift's `panesBar`,
/// `panesOpacity` and `vignette`): the same on each of your devices.
#[derive(Clone, Debug, PartialEq)]
pub struct LookConfig {
    /// a panel's bar with several panels
    pub bar: PaneBar,
    /// every panel's own sky, 0.1 to 1 (1: solid): below 1 what's behind the panels shows through
    pub opacity: f64,
    /// how much a movie behind the window blurs, 0 (sharp) to 1 (strongly)
    pub blur: f64,
    /// how strongly the window's background darkens toward its edges, 0 (off) to 1 (black at the edges)
    pub vignette: f64,
    /// the bar at the window's foot with the keys that work now
    pub hints: bool,
}

impl Default for LookConfig {
    fn default() -> Self {
        LookConfig { bar: PaneBar::Hover, opacity: 1., blur: 0., vignette: 0., hints: true }
    }
}

impl LookConfig {
    /// From GetConfig's values: each one not set, or not of its kind, is its default; the opacity is kept to 0.1–1 and
    /// the vignette to 0–1, as AppConfig.swift reads them.
    pub fn from_config(values: &serde_json::Map<String, Value>) -> LookConfig {
        let number = |k: &str| values.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
        LookConfig {
            bar: PaneBar::from_config(values.get(PANES_BAR_KEY).and_then(Value::as_str)),
            opacity: number(PANES_OPACITY_KEY).map_or(1., |v| v.clamp(LEAST_OPACITY, 1.)),
            blur: number(PANES_BLUR_KEY).map_or(0., |v| v.clamp(0., 1.)),
            vignette: number(VIGNETTE_KEY).map_or(0., |v| v.clamp(0., 1.)),
            hints: values.get(HINTS_KEY).and_then(Value::as_bool).unwrap_or(true),
        }
    }
}

/// `app.posts.live` in GetConfig's values: agents' posts shown as they write them
pub const LIVE_POSTS_KEY: &str = "app.posts.live";

/// A post an agent is writing (MB-1206): what it says so far. Not a post: it isn't saved, counted, read or answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// drawn as a post is: its own id, its author, when it was first heard of, its blocks so far
    pub post: Post,
    /// the post it became, once core has said so and until that post is here
    pub became: Option<String>,
}

/// This Mac's device key as a live board knows it (terminals-signing.md, "One check per device").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceState {
    /// being made, or told to core
    Registering,
    /// core has it; none of your devices that's in has let it in yet
    Waiting,
    /// let in: your machines take what it signs
    In,
    /// it couldn't be made or registered: why
    Problem(String),
}

/// What [`Board::trace_before`] gives: a page of older work, word that it's on its way, or that there's none.
#[derive(Clone, Debug, PartialEq)]
pub enum TracePage {
    /// the work before then; its spans count from its own `started`
    Page(pb::WaterfallView),
    /// a live board asking core: ask again once `version()` goes up
    Loading,
    /// nothing older
    End,
}

/// A machine's key to compare with what the machine shows before anything is sealed to it (terminals-signing.md §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyCheck {
    pub machine: String,
    pub fingerprint: String,
}

/// What picking a terminal's row does (the Terminals screen).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowAction {
    /// its bytes are here: show it
    Show,
    /// opened elsewhere: one like it can be opened here
    OpenHere,
    /// nothing opens until this Mac's device is let in ([`APPROVE`])
    Approve,
    /// it can't be opened here: why
    Blocked(String),
    /// its machine is offline ([`AWAY`]): nothing opens until it's back
    Away,
}

/// What a row says while this Mac's device waits to be let in.
pub const APPROVE: &str = "Approve this Mac in Settings › Devices";

/// What a row says while its machine is offline.
pub const AWAY: &str = "Away";

/// Whether a terminal's machine is offline: the board has a node on it, and none of its nodes there is online. A
/// machine the board has no node for isn't taken as away (a board that lists no nodes says nothing about them).
pub fn machine_away(machine: &pb::MachineRef, nodes: &[Node]) -> bool {
    let on_it = |n: &&Node| {
        n.machine.as_option().is_some_and(|m| {
            if !m.id.is_empty() && !machine.id.is_empty() { m.id == machine.id } else { !m.name.is_empty() && m.name == machine.name }
        })
    };
    let mut its = nodes.iter().filter(on_it).peekable();
    its.peek().is_some() && its.all(|n| !n.online)
}

/// What picking a terminal does: nothing while its machine is `away`; shown when this app holds it (`here`) or the
/// board signs nothing; otherwise opened here, once this Mac's device is in.
pub fn row_action(here: bool, away: bool, device: Option<&DeviceState>) -> RowAction {
    if away {
        return RowAction::Away;
    }
    match device {
        None => RowAction::Show,
        Some(_) if here => RowAction::Show,
        Some(DeviceState::In) => RowAction::OpenHere,
        Some(DeviceState::Waiting | DeviceState::Registering) => RowAction::Approve,
        Some(DeviceState::Problem(why)) => RowAction::Blocked(why.clone()),
    }
}

/// Where a terminal is, for its row: [`AWAY`] while its machine is offline; on a board that signs, here or the device
/// that opened it. None otherwise (the fixture's rows say only their machine).
pub fn row_state(t: &Terminal, here: bool, away: bool, device: Option<&DeviceState>) -> Option<String> {
    if away {
        return Some(AWAY.into());
    }
    device?;
    if here {
        return Some("Here".into());
    }
    Some(match t.device.as_option().map(|d| d.name.as_str()).filter(|n| !n.is_empty()) {
        Some(name) => format!("On {name}"),
        None => "Opened elsewhere".into(),
    })
}

pub trait Board {
    /// who you are, as posts say it
    fn me(&self) -> String;
    /// your member id (GetMe's), as a decision names who decides (VEL-170); empty until core has said
    fn me_id(&self) -> String {
        String::new()
    }
    fn counts(&self) -> Counts;
    fn projects(&self) -> Vec<Project>;
    /// your channels and DMs (ListChannels: those you're in), newest activity first
    fn channels(&self) -> Vec<Channel>;
    /// how far your channels have got (ListChannels): Loading until core first answers
    fn channels_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// A channel by its id: one of yours, else one opened or listed here (a link's, Browse's, the Inbox's). A live
    /// board asks core for one it hasn't (GetChannel) and its version goes up when the answer comes.
    fn channel(&self, id: &str) -> Option<Channel> {
        self.channels().into_iter().chain(self.inbox()).chain(self.needs_you()).find(|c| c.id == id)
    }
    /// your groups (ListGroups), in your order, each with its channels in order; a channel in none is listed after them
    fn groups(&self) -> Vec<Group>;
    /// New Group (CreateGroup), last: the group, or the error line in core's words
    fn create_group(&mut self, _name: &str) -> Result<Group, String> {
        Err(writes::CANT.into())
    }
    /// UpdateGroup's name
    fn rename_group(&mut self, _group: &str, _name: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// UpdateGroup's folded: shown folded in your sidebar
    fn fold_group(&mut self, _group: &str, _folded: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// DeleteGroup: its channels are in no group then
    fn delete_group(&mut self, _group: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// UpdateGroup's after: below that group (None: first)
    fn move_group(&mut self, _group: &str, _after: Option<&str>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// MoveChannel: into one of your groups after another of its channels (`after` None: first), or (`group` None) in none
    fn move_channel(&mut self, _channel: &str, _group: Option<&str>, _after: Option<&str>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// JoinChannel: it's in your sidebar then
    fn join_channel(&mut self, _channel: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// LeaveChannel: out of your sidebar until you post there or join again (a DM can't be left)
    fn leave_channel(&mut self, _channel: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Asks core for the workspace's channels you're not in, by name and topic (BrowseChannels); "" is all of them
    fn browse(&mut self, _query: &str) {}
    /// what BrowseChannels found for these words, newest first; None until it has answered them
    fn browsed(&self, _query: &str) -> Option<Vec<Channel>> {
        None
    }
    /// how far that has got
    fn browse_load(&self, _query: &str) -> ListLoad {
        ListLoad::Loading
    }
    /// A project's open channels (by its id or key), newest activity first: those linked to it or to an item under it,
    /// and those with a post about one (ListChannels' `item`); yours or not. None until core has answered; a live board
    /// asks it the first time, and again once a channel has changed.
    fn project_channels(&self, _project: &str) -> Option<Vec<Channel>> {
        None
    }
    /// how far that has got
    fn project_channels_load(&self, _project: &str) -> ListLoad {
        ListLoad::Loading
    }
    /// the Inbox: threads with something new for you
    fn inbox(&self) -> Vec<Thread>;
    /// Needs you: threads waiting on you
    fn needs_you(&self) -> Vec<Thread>;
    /// a project's tasks (by id or key), in rank order
    /// who can be @mentioned: the workspace's people, agents and robots (you included; the picker leaves you out)
    fn members(&self) -> Vec<Member> {
        Vec::new()
    }
    fn tasks(&self, project: &str) -> Vec<Task>;
    /// Asks core for one task by its id or ref (MB-12) that no list here holds: made since its project was read, or
    /// past what was read of it (VEL-164). It joins its project's list when core answers; a link to it waits for it.
    fn want_task(&self, _task: &str) {}
    /// a project's epics (by id or key), in rank order
    fn epics(&self, _project: &str) -> Vec<Epic> {
        Vec::new()
    }
    /// the sprints of a project's team
    fn sprints(&self, _project: &str) -> Vec<Sprint> {
        Vec::new()
    }
    /// moves a task to a state of its kind, by the state's name ("In progress"); the task as it is now. It shows at
    /// once and core is told after (`TransitionTask {task, to}`); one core turns down is put back unless changed since,
    /// its line in `take_refused` (task_writes.rs). None: no such task or state here.
    fn move_task(&mut self, _task: &str, _state: &str) -> Option<Task> {
        None
    }
    /// takes a task's last move back, to `back` (the state it left), at once: the live one sends `UndoMove` with the
    /// move core answered that move with (a move back while it hasn't answered yet)
    fn undo_move(&mut self, task: &str, back: &str) -> Option<Task> {
        self.move_task(task, back)
    }
    /// moves one end of a task's or an epic's plan (by id or ref): its `start` or `target` to a day, None clears it.
    /// At once, core told after (`UpdateTask`/`UpdateEpic`, that field in the update mask, at the revision it was read
    /// at: someone's change since is turned down, `task_writes::CHANGED_SINCE`). Err: not here, nothing changed.
    fn replan(&mut self, _item: &str, _end: PlanEnd, _day: Option<Ymd>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// an extension's pane (Linear's board here), as the API describes it
    fn panes(&self) -> Vec<Pane>;
    /// Sends what a person did in a pane's blocks to its extension, as the Swift app does (the stream's `pane` frame
    /// with `input`); a number to ask `pane_answer` by. Err at once when it can't go (no stream, the pane isn't open,
    /// or that pane's block is still waiting on its last input: one waits per pane and block).
    fn pane_input(&mut self, _pane: &str, _input: PaneInput) -> Result<u64, String> {
        Err("This board can't send what's done in a pane.".into())
    }
    /// what came of an input `pane_input` sent: waiting, taken, refused and why, or lapsed (no answer in time); None for
    /// a number it never gave. Taken only once the content of the input's own block moves: content the node sends on
    /// its own that leaves that block as it was settles nothing.
    fn pane_answer(&self, _ticket: u64) -> Option<PaneAnswer> {
        None
    }
    // EXT-220: a page pane (page_pane.rs)
    /// Asks a page pane's node for one of its files (`paneCtl get {path, req}`): a number to ask `page_file` by. Err at
    /// once when it can't go (no stream, the pane isn't open).
    fn page_get(&mut self, _pane: &str, _path: &str) -> Result<u64, String> {
        Err("This board can't show an extension's page.".into())
    }
    /// What came of `page_get`, given once: None while its parts are still coming; Err when the pane closed or no last
    /// part came within 30 s.
    fn page_file(&mut self, _req: u64) -> Option<Result<PageFile, String>> {
        None
    }
    /// A page pane's messages from its node (`pane message {data}`) since last asked, oldest first.
    fn page_messages(&mut self, _pane: &str) -> Vec<Value> {
        Vec::new()
    }
    /// The file a page pane opens on, as its node's `opened` said; None: not heard here (it opens on index.html).
    fn page_path(&self, _pane: &str) -> Option<String> {
        None
    }
    /// What a page posted (`page_pane::page_input`), as the pane's next input. Nothing answers it: a page has no blocks
    /// to change, so the next one goes at once.
    fn page_input(&mut self, _pane: &str, _input: Value) -> Result<(), String> {
        Err("This board can't send what's done in a pane.".into())
    }
    /// the terminals open on your machines (a shell, an agent's session), newest first; their bytes come on the
    /// stream (`term` frames), not from here
    fn terminals(&self) -> Vec<Terminal> {
        Vec::new()
    }
    /// how far your terminals and the machines' nodes have come (Open a terminal says it while it has no rows): a board
    /// with nothing to load has them
    fn terminals_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// Retry after they failed: Loading until core answers
    fn reload_terminals(&mut self) {}
    /// a terminal's bytes (the stream's `term` frames for it) and where what you type in it goes; None: the board has
    /// no stream for it (not open, or a board that doesn't carry terminals yet)
    fn terminal_stream(&self, _id: &str) -> Option<TerminalStream> {
        None
    }
    // dd-files
    /// a video pane's pictures (docs/dev/video.md), the same feed each time it's asked for while the pane is open;
    /// None for one this app didn't open (its key is the opener's: "This video was opened on another device")
    fn video_feed(&self, _pane: &str) -> Option<std::sync::Arc<dyn VideoFeed>> {
        None
    }
    // dd-panes (VEL-103)
    /// a screen pane's control from here (EXT-60; pane_control.rs): what its node last said of the grant, and whether
    /// one's been asked for; off for a pane that can't be controlled, or on a board that doesn't control any
    fn pane_control(&self, _pane: &str) -> PaneControl {
        PaneControl::default()
    }
    /// The Control switch: on signs a grant for an hour with this device's key and sends it (`ControlPane`), which the
    /// node answers (`pane_control` shows it); off gives the keys back here at once, and core is told after. Err: it
    /// can't be asked for at all (no stream, a pane that isn't a screen's); a refusal after shows in `pane_control`.
    fn set_pane_control(&mut self, _pane: &str, _on: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// An input to the controlled Mac (the pointer, a scroll, a key, a paste), as the pane's next input: only while
    /// its grant holds. Nothing answers it, unlike `pane_input`'s.
    fn pane_remote(&mut self, _pane: &str, _event: RemoteEvent) -> Result<(), String> {
        Err("control is off".into())
    }
    /// this Mac's device key as the board knows it, on a board that signs what it opens (a live one); None for one that
    /// signs nothing (the fixture), whose terminals all show as they are
    fn device_state(&self) -> Option<DeviceState> {
        None
    }
    /// whether this app holds a terminal's key, so its bytes can be shown here (a board that signs nothing: all)
    fn holds_terminal(&self, _id: &str) -> bool {
        true
    }
    /// opens a terminal like `like` (its machine, kind, agent and folder) here, signed by this Mac's device: started
    /// now, and listed as this app's once core has it. Err at once when it can't be (the device isn't in).
    fn open_terminal(&self, _like: &Terminal) -> Result<(), String> {
        Err("This board opens no terminals.".into())
    }
    /// a machine's key for the person to compare with what the machine shows, while an open waits on it (§6)
    fn key_check(&self) -> Option<KeyCheck> {
        None
    }
    /// their answer: it matches (trust it from now on), or not (nothing is sealed to it)
    fn answer_key_check(&self, _trust: bool) {}
    /// the last open that didn't work, and why
    fn open_problem(&self) -> Option<String> {
        None
    }
    /// a thread's posts, oldest first
    fn posts(&self, thread: &str) -> Vec<Post>;
    /// the same, shared: a board that keeps its posts behind an `Arc` hands that out without copying them
    fn posts_shared(&self, thread: &str) -> std::sync::Arc<Vec<Post>> {
        std::sync::Arc::new(self.posts(thread))
    }
    /// Posts being written in the thread's main stream, or in `root`'s side thread, oldest first (MB-1206): a live board
    /// asks core for them as they're asked for here, unless [`LIVE_POSTS_KEY`] is false. Read them before the posts: one whose
    /// `became` is among those is that post now.
    fn drafts(&self, _thread: &str, _root: Option<&str>) -> Vec<Draft> {
        Vec::new()
    }
    /// Whether any post is being written where you're looking: a view looks at the board more often then.
    fn writing(&self) -> bool {
        false
    }
    /// A post's side thread: the post first, then its replies, oldest first (ListPosts with `in_thread`: core's side
    /// thread, its replies never in the main stream unless sent `also_in_channel`). A live board loads it the first time
    /// it's asked and answers what it has meanwhile (the post alone, or nothing), its version going up once it's in.
    fn side_posts(&self, _thread: &str, _root: &str) -> Vec<Post> {
        Vec::new()
    }
    /// who wrote a thread's posts, each author once as (id, name): without copying the posts where a board can say
    fn post_authors(&self, thread: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = vec![];
        for p in self.posts(thread) {
            if let Some(a) = p.author.as_option() {
                let k = (a.id.clone(), a.name.clone());
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
        out
    }
    /// how many posts a thread has: without copying them where a board can say (`posts` clones them all)
    fn post_count(&self, thread: &str) -> usize {
        self.posts(thread).len()
    }
    /// what's around a thread's posts (ListPosts' `activity`): each post's reactions, side thread and the references its
    /// words name. A post with none has no entry.
    fn activity(&self, _thread: &str) -> Vec<PostActivity> {
        Vec::new()
    }
    /// the summaries of everything a thread's posts link, once each (ListPosts' `linked`): members, tasks, files…
    fn linked(&self, _thread: &str) -> Linked {
        Linked::default()
    }
    /// who's at work in a thread, one line each (thread.status): working, quiet, waiting, overdue, offline
    fn status(&self, _thread: &str) -> Vec<StatusLine> {
        Vec::new()
    }
    /// VEL-145: who's in a thread now (GetThread's `present`, then thread.present): faces at its top
    fn present(&self, _thread: &str) -> Vec<pb::Presence> {
        Vec::new()
    }
    /// VEL-145: the agents' runs going on in a thread (GetThread {include_runs}, then run.updated), oldest first: a
    /// row each above the reply box, with Stop
    fn thread_runs(&self, _thread: &str) -> Vec<pb::Run> {
        Vec::new()
    }
    /// an image file's bytes (PNG, JPEG, WebP…), once the board has them; a live one starts the download and answers
    /// None until it's in
    fn image(&self, _file: &str) -> Option<Vec<u8>> {
        None
    }
    /// sends a reply; the post as the board has it
    fn reply(&mut self, thread: &str, text: &str) -> Option<Post>;
    /// Sends a reply with its target and files (the fixture stores the post and the files' bytes; a live board uploads
    /// the files first). A board that can't take files says so rather than posting the words without them.
    fn send(&mut self, thread: &str, out: Outgoing) -> Result<Post, SendError> {
        if !out.files.is_empty() {
            return Err(SendError("this board can't take files yet".into()));
        }
        self.reply(thread, &out.text).ok_or_else(|| SendError("the board didn't take it".into()))
    }
    /// What typing "/" in a reply offers (core's ListCommands); the fixture's few until a board asks core.
    fn commands(&self) -> Vec<Command> {
        fixture_commands()
    }
    /// What can come next after `/command ` with `typed` the rest of the line so far: from `commands()`' verbs,
    /// arguments, choices and flags (`command_args_of`). A board that knows more (a live machine's folders) answers here.
    fn command_args(&self, command: &str, typed: &str) -> Vec<ArgChoice> {
        command_args_of(&self.commands(), command, typed)
    }
    /// Runs a slash command as you (core's RunCommand: `args` the rest of the line, `thread` where it was typed), and
    /// its answer, for you only (it can hold a new token: shown once). A private one (/token, /member) never posts.
    fn run_command(&mut self, command: &str, _args: &str, _thread: Option<&str>) -> Result<String, SendError> {
        Err(SendError(format!("/{command} can't run on this board yet")))
    }
    /// MB-1190: a verb that opens its extension's form (`/gdrive add aurelio`), run where it was typed (`channel`, and
    /// `in_thread`'s thread when there): core's card for it, in progress, by its post id, which the form passes on as it
    /// signs in or stores. Err: refused or offline, and the line stays in the box.
    fn run_form_command(&mut self, command: &str, _args: &str, _channel: &str, _in_thread: Option<&str>) -> Result<String, SendError> {
        Err(SendError(format!("/{command} can't run on this board yet")))
    }
    /// MB-1190: a command's card's Cancel, or its form closed (CancelCommand): only whoever ran it; one that has ended
    /// already stays as it is.
    fn cancel_command(&mut self, _post: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// marks a channel read (Next's own name for it: VEL-186): its own posts, not the replies in its threads
    fn read(&mut self, thread: &str);
    /// Marks the thread of `root` (a post in `channel`) read, all of it (UpdateThreadReadState): nothing new in its line
    /// at once. Nothing when it has nothing unread.
    fn read_thread(&mut self, _channel: &str, _root: &str) {}
    /// Makes a channel (CreateChannel), you in it, with its first post when there's one (`out`; its files' uploads
    /// started with `start_upload` for channel "", `tickets` in `out.files`' order): the channel, or core's words.
    fn create_channel_with(&mut self, name: &str, topic: Option<&str>, out: &Outgoing, _tickets: &[u64]) -> Result<Channel, String> {
        if out.files.is_empty() && out.text.trim().is_empty() {
            self.create_channel(name, topic)
        } else {
            Err("this board can't start a channel with a post yet".into())
        }
    }
    /// Makes a channel with no posts (CreateChannel): the channel, or the error line in core's words.
    fn create_channel(&mut self, _name: &str, _topic: Option<&str>) -> Result<Channel, String> {
        Err("this board can't make channels yet".into())
    }
    /// The DM with someone, by handle (OpenDm): the one you have, else a new one; or the error line in core's words.
    fn open_dm(&mut self, _handle: &str) -> Result<Channel, String> {
        Err("this board can't open DMs yet".into())
    }
    /// MB-1125: a thread's posts older than those held: one more page (`to` None: scrolled to the oldest held), or back
    /// to the post `to` (a link to it). True: they're coming, else there are none (a board that has them all at once).
    fn older(&self, _thread: &str, _to: Option<&str>) -> bool {
        false
    }
    /// Whether a thread's posts are still coming: none here yet, or older pages on their way (VEL-64), so the thread
    /// can say it's loading rather than look empty. A board that has them all at once says false.
    fn posts_loading(&self, _thread: &str) -> bool {
        false
    }
    /// A thread's newest reply for its row ("James: looks good"); None: it has none yet (core's `last_post` is unset
    /// until there's one), or the board doesn't know it, and the row shows how the thread starts.
    fn thread_last_post(&self, _thread: &str) -> Option<LastPost> {
        None
    }
    /// how far Today has got (GetToday)
    fn today_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// how far the projects have got (ListProjects)
    fn projects_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// Asks the board for posts, threads, files and tasks with these words (SearchPosts, VEL-67). The caller waits
    /// for typing to pause first (about 250 ms, as SearchResultsView's `.task(id:)`); words asked again are asked
    /// again, their last answer kept until the new one comes.
    fn search(&mut self, _query: &str) {}
    /// What the board found for these words; None until it has answered them (or a board that can't search).
    fn search_results(&self, _query: &str) -> Option<SearchResults> {
        None
    }
    /// How far a search for these words has got: Loading from being asked until core answers, Failed in core's
    /// words (its last results stay). A board that can't search says so.
    fn search_load(&self, _query: &str) -> ListLoad {
        ListLoad::Failed { why: "This board can't search.".into(), offline: false }
    }
    /// how far your settings have got (GetConfig): until they're read, what comes from them (the sidebar's items) is
    /// the defaults', not yours
    fn config_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// asks the data to reload (a live one asks core; the fixture has nothing to ask)
    fn refresh(&mut self) {}
    /// Goes up whenever what the methods give has changed (a live board's cache filling), so a view can draw again;
    /// a board that never changes by itself says 0.
    fn version(&self) -> u64 {
        0
    }
    /// Whether the first load is in (a live board's channels and threads): links opened from outside the app wait for
    /// it (VEL-94). A board with nothing to load has it from the start.
    fn loaded(&self) -> bool {
        true
    }

    // Settings' (vel29-settings): read-only for now. A board that hasn't them yet has none.
    /// you, as the workspace has you: name, handle, role (`GetMe`)
    fn profile(&self) -> Option<Member> {
        None
    }
    /// the board you're signed in to, and whether it's live
    fn connection(&self) -> Connection {
        Connection::default()
    }
    /// core refused the sign-in and the Keychain had no other (VEL-87): the app says to sign in again
    fn signed_out(&self) -> bool {
        false
    }
    /// VEL-181: how many times you've signed out of this Mac since launch (Settings' Sign Out): not core refusing the
    /// sign-in
    fn sign_outs(&self) -> u64 {
        0
    }
    /// signed in again (a pairing kept a new token): the board takes it and carries on, no relaunch; false: it had
    /// none to take
    fn sign_in_again(&mut self) -> bool {
        false
    }
    /// this Mac woke from sleep: its live updates connect again at once
    fn reconnect(&self) {}
    /// your devices' keys, this one's `current` (`ListDevices`)
    fn devices(&self) -> Vec<Device> {
        vec![]
    }
    /// the apps signed in as you (`ListApps`)
    fn apps(&self) -> Vec<pb::App> {
        vec![]
    }
    /// the workspace's nodes: version, online, keep-awake, extensions (`ListNodes`)
    fn nodes(&self) -> Vec<Node> {
        vec![]
    }
    /// this Mac's machine, as its own node says (machines::LocalFacts), while the app is attached to it
    fn this_machine(&self) -> Option<String> {
        None
    }
    /// machines' keys for secrets: approved, waiting, or a new one to approve (`ListMachines`)
    fn machine_keys(&self) -> Vec<Machine> {
        vec![]
    }
    // Machines (next-machines; machines.rs). Defaults say "not yet", so a board that hasn't these still builds.
    /// core and the workspace, with core's time now (`GetWorkspaceStatus`); None until it's read
    fn workspace_status(&self) -> Option<pb::WorkspaceStatus> {
        None
    }
    /// agents' latest runs, newest first (`ListRuns`, 30 of them): Machines lists those that failed today
    fn recent_runs(&self) -> Vec<pb::Run> {
        vec![]
    }
    /// every machine's parts, each with what it needs (`ListHealth {all: true}`); None until it's read
    fn health(&self) -> Option<Vec<pb::Health>> {
        None
    }
    /// a machine's permission rules, by its name (`ListPermissionRules {machine}`: its node reads them); None until
    /// they're read
    fn permission_rules(&self, _machine: &str) -> Option<machines::Rules> {
        None
    }
    /// a telemetry panel's events (`ListTelemetryEvents {events}`, `agents` for who arrived) for the last `days` days,
    /// today the last of them; None until they're read
    fn telemetry_events(&self, _events: &str, _days: i32) -> Option<Vec<pb::TelemetryEvent>> {
        None
    }
    /// everything added to Pointman: extensions, MCP servers, harnesses, behaviours, profiles (`ListExtensions`)
    fn extensions(&self) -> Vec<Extension> {
        vec![]
    }
    /// VEL-189: how the last read of them went: Loading until the first, Failed keeping the list already here
    fn extensions_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// VEL-189: the extensions read again (the manager showing, its Retry)
    fn reload_extensions(&mut self) {}
    /// VEL-189: an extension's last change from here (`change_extension`) and where it's got to
    fn extension_change(&self, _id: &str) -> Option<extensions::Changing> {
        None
    }
    /// VEL-189: the marketplace's list as far as it's come; a live board asks it the first time, and again once it's old
    fn market(&self, _query: &marketplace::Query) -> marketplace::Answer {
        marketplace::Answer::default()
    }
    /// its next page
    fn market_more(&mut self, _query: &marketplace::Query) {}
    /// Retry: the list asked again
    fn market_retry(&mut self, _query: &marketplace::Query) {}
    /// an extension's page there, by `publisher/id`, and how it's got; asked as `market` is
    fn market_page(&self, _path: &str) -> (Option<marketplace::Detail>, ListLoad) {
        (None, ListLoad::Loaded)
    }
    /// a publisher's cards: where what's installed has its icon from
    fn market_of(&self, _publisher: &str) -> Vec<marketplace::Card> {
        vec![]
    }
    /// an icon of the index's, on this Mac; None until it's here
    fn market_icon(&self, _url: &str) -> Option<std::path::PathBuf> {
        None
    }
    /// the workspace's name (`GetWorkspace`'s `workspace.name`); None: not loaded yet
    fn workspace_name(&self) -> Option<String> {
        None
    }
    /// how many days core keeps agents' runs' words, 0 for good (`GetWorkspace`'s `workspace.trace_days`); None: not
    /// loaded yet
    fn trace_days(&self) -> Option<i32> {
        None
    }
    /// Keeps agents' runs' words `days` days, 0 for good (`UpdateWorkspace {changes: {traceDays}}`, as Swift's
    /// `setTraceDays`): `trace_days` is the new value at once, and core is told after. One core turns down is put back,
    /// unless it's been changed since, and its line ("Couldn't change Traces kept for: …") waits in `take_refused`. An
    /// Err: not yours to change (`owns_workspace`), or not known yet; nothing changed.
    fn set_trace_days(&mut self, _days: i32) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// whether Traces kept for is yours to change: you're the workspace's owner or an admin (`GetWorkspace`'s `role`,
    /// as Swift's `TraceKeep.canChange`); None: not loaded yet
    fn owns_workspace(&self) -> Option<bool> {
        None
    }
    /// whether you're the workspace's owner (`GetWorkspace`'s `role`): a machine's settings are its key's approver's
    /// and the owners' (Swift's `AwakeAccess.canChange`); None: not loaded yet
    fn owner_of_workspace(&self) -> Option<bool> {
        None
    }
    /// Changes one of a machine's keep-awake settings, by the machine's name (`UpdateNodeSettings {machine, settings,
    /// update_mask, version}`, the mask naming that one path, the version its node last reported): it shows in
    /// `nodes()` at once, core is told after, one change at a time, each with the version the last one's answer brought.
    /// Where it's got to is `awake_phase`; one core turns down is put back, unless it's been changed again since. An
    /// Err: the machine isn't known, nothing changed.
    fn keep_awake(&mut self, _machine: &str, _edit: awake::Edit) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// where a machine's last keep-awake change has got to (Swift's `AwakeEditor.phase`)
    fn awake_phase(&self, _machine: &str) -> awake::Phase {
        awake::Phase::Idle
    }
    /// the vault's items by name, with their kind, note and expiry (`ListSecrets`): never a value, which core doesn't
    /// have
    fn secrets(&self) -> Vec<pb::Secret> {
        vec![]
    }
    /// VEL-130: how the last read of the vault went: Loading until the first, Failed keeping the list already here
    fn secrets_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// VEL-130: when the list `secrets` gives was read (unix seconds); None before the first read
    fn secrets_read_at(&self) -> Option<i64> {
        None
    }
    /// VEL-130: the vault read again (`/secrets list` opening, its Retry)
    fn reload_secrets(&mut self) {}
    /// where a web link opens (`GetConfig`'s `app.links.open`); the default until it's loaded
    fn links_open(&self) -> LinksOpen {
        LinksOpen::default()
    }
    /// your Today's sections, in order (`GetConfig`'s `app.today.sections`); the default until it's loaded
    fn today_sections(&self) -> Vec<String> {
        today_from_config(None)
    }
    /// your sidebar's items, in your order (`GetConfig`'s `app.sidebar.items`); the default until it's loaded
    fn sidebar_items(&self) -> Vec<String> {
        sidebar_from_config(None)
    }
    /// your terminal panes' settings (`GetConfig`'s `app.panes.terminal.*`); the defaults until they're loaded
    fn terminal_config(&self) -> TerminalConfig {
        TerminalConfig::default()
    }
    /// your panels' bar and opacity and the window's vignette (`GetConfig`'s `app.panes.bar`, `app.panes.opacity`,
    /// `app.vignette`); the defaults until they're loaded
    fn look_config(&self) -> LookConfig {
        LookConfig::default()
    }
    /// whether this Mac checks for a newer build by itself (`GetConfig`'s `app.mac.updates`); on until it's loaded, as
    /// app.toml's default
    fn mac_updates(&self) -> bool {
        true
    }
    /// your keys (`GetConfig`'s `app.keys.<id>` that are lists, by that name), as the Swift app reads them; none until
    /// they're loaded (every action's own keys)
    fn your_keys(&self) -> std::collections::HashMap<String, Vec<String>> {
        Default::default()
    }
    /// Your keys as core last gave them on this Mac (the app keeps them between launches): `your_keys` gives them until
    /// core has said, offline too, and core's replace them once it does. A board with no core to wait for has its own.
    fn start_with_keys(&mut self, _kept: std::collections::HashMap<String, Vec<String>>) {}
    /// who controls this Mac's panes from another device, as core's `pane.controlled` events have said (controlled.rs)
    fn controlled(&self) -> controlled::Controlled {
        Default::default()
    }
    /// whether this device shares its panes with your other devices that share (its `Device.shares`, unset: no);
    /// None while core doesn't list this device
    fn shares_panes(&self) -> Option<bool> {
        None
    }

    // Today (docs/dev/today.md; next-today). Defaults say "not yet", so a board that hasn't these still builds.

    /// Today: your sections in your order, core's with their blocks (`GetToday`); None until it's read
    fn today(&self) -> Option<today::Today> {
        None
    }
    /// Sends what you did on a Today section's block, as the Swift app's TodayStore does (`InputTodaySection`: the
    /// section, the block's name, the input): a number to ask `today_answer` by. Err at once when it can't go.
    fn today_input(&mut self, _section: &str, _block: &str, _input: today::TodayInput) -> Result<u64, String> {
        Err("Today's inputs: not in Pointman yet".into())
    }
    /// what came of an input `today_input` sent: waiting, taken (its section as it is now) or refused and why; None
    /// for a number it never gave
    fn today_answer(&self, _ticket: u64) -> Option<TodayAnswer> {
        None
    }
    /// your todos' days, newest first, with how many were done and left open (`ListTodoDays`); None until read
    fn todo_days(&self) -> Option<Vec<today::TodoDay>> {
        None
    }
    /// a day's todos (`ListTodos` with `day`, YYYY-MM-DD): those done that day and those left open; None until read
    fn todos(&self, _day: &str) -> Option<today::ListTodosResponse> {
        None
    }
    /// the thread a post is in, as far as this board knows (a link names a post alone): None until it's found. A
    /// live board asks core for one it hasn't loaded, and its version goes up when the answer comes.
    fn post_channel(&self, _post: &str) -> Option<String> {
        None
    }
    /// the channel core says a post is in (`Post.channel`), once the board has the post; None when it hasn't, or core
    /// didn't say: never the list it was found in, which can be another channel's (VEL-207)
    fn post_own_channel(&self, _post: &str) -> Option<String> {
        None
    }
    /// the post whose side thread a post is in, once the board knows the post (GetPost's `in_thread`); None: in its
    /// thread's main stream, or not known yet
    fn post_in_thread(&self, _post: &str) -> Option<String> {
        None
    }
    /// whether core has said it hasn't this post for you (GetPost: not found, or not yours to see), so a link to it
    /// says so rather than waiting for its thread
    fn post_gone(&self, _post: &str) -> bool {
        false
    }

    // Pinned (docs/dev/pins.md; next-pinned).

    /// your pinned posts and side threads, the newest pin first (`ListPostPins`, kept current by `pin.added` and
    /// `pin.removed`); None until they're read
    fn pins(&self) -> Option<Vec<Pin>> {
        None
    }

    // Writes (VEL-46; writes.rs). Each shows at once and core is told after; one core turns down is put back as it
    // was, and its line waits in `take_refused`. An Err: the board can't do it, and nothing changed.

    /// whether you've pinned the post: Some(true) with its side thread, None not pinned (or not known)
    fn pinned(&self, post: &str) -> Option<bool> {
        self.pins().and_then(|l| l.iter().find(|p| p.post == post).map(|p| p.side))
    }
    /// pins it (`PinPost {post, side}`), with its side thread when `side`: pinned already, only its side changes
    fn pin_post(&mut self, _post: &str, _side: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// unpins it (`UnpinPost {post}`); one core says wasn't pinned is unpinned all the same
    fn unpin_post(&mut self, _post: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// whether you follow the side thread of `root` (a post in its thread's main stream); None until your follows
    /// are read (`ListFollows`, kept current by `follow.updated`)
    fn following(&self, _root: &str) -> Option<bool> {
        None
    }
    /// the threads you follow, newest reply first (ListFollows; followed.rs)
    fn followed(&self) -> Vec<followed::Followed> {
        vec![]
    }
    /// how far they've got: Loading until core first answers
    fn followed_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// follows its side thread (`CreateFollow {post}`), or stops (`DeleteFollow {post}`)
    fn follow(&mut self, _root: &str, _on: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Your reaction on a post (VEL-74; reactions.rs): on if it wasn't yours, off if it was, as Swift's `react`
    /// (`CreateReaction {post, emoji}`, `DeleteReaction {post, emoji}`). Ok: whether yours is on now.
    fn react(&mut self, _post: &str, _emoji: &str) -> Result<bool, String> {
        Err(writes::CANT.into())
    }
    /// Stop on the banner: the pane's grant ends (`ControlPane {pane}` with no grant)
    fn stop_control(&mut self, _pane: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Adds an MCP server (`adding`), or changes the one of that name to be as the draft says (CreateMcpServer, or
    /// UpdateMcpServer with every field; mcp_writes.rs): in `extensions` at once, and core is told after. One core
    /// turns down is put back, and its line ("Couldn't add git: …") waits in `take_refused`. An Err: something's wrong
    /// with the draft, not yours to change, or a name that's there already (or isn't, for a change); nothing changed.
    fn save_mcp_server(&mut self, _draft: McpDraft, _adding: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Removes an MCP server from every machine and agent (DeleteMcpServer): gone from `extensions` at once; one core
    /// turns down comes back ("Couldn't remove it: …")
    fn remove_mcp_server(&mut self, _name: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// the lines of writes core turned down since last asked, each put back already ("Couldn't pin it: …")
    fn take_refused(&mut self) -> Vec<String> {
        vec![]
    }
    /// dd-files: a secret sealed on this Mac to each machine core names, and stored (vault.rs, Swift's VaultWrite);
    /// what it came to waits for `take_secret_stored`. Err: it couldn't start.
    fn store_secret(&mut self, _draft: vault::SecretDraft) -> Result<(), String> {
        Err(vault::NO_SECRETS.into())
    }
    /// what a store came to, the first not yet taken
    fn take_secret_stored(&mut self) -> Option<vault::SecretStored> {
        None
    }
    /// VEL-103: what extensions need from a person, from each node's report (ext_forms.rs). A pane's credential block,
    /// and Machines' Fix, open the store sheet on one of these; its draft goes to `store_secret`.
    fn extension_forms(&self) -> Vec<ext_forms::ExtensionForm> {
        ext_forms::all(&self.nodes())
    }
    /// Changes some of your settings (`UpdateConfig {version, values, on}`, as Swift's `setConfig`): `links_open`,
    /// `today_sections`, `terminal_config`, `mac_updates` and `your_keys` read the new values at once, and core is told
    /// after. A value of null takes the key off (back to its default). One core turns down is put back unless it's been
    /// changed since, and its line ("Couldn't save that: …") waits in `take_refused`. An Err: nothing changed or sent
    /// (this Mac's own setting before core has said its name: `config_writes::NO_DEVICE`).
    fn set_config(&mut self, _values: Vec<(String, Value)>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// EXT-190: one of your settings as it reads now, by its key, whatever it is (`app.panes.blur`, an extension's
    /// `app.ext.<id>.<key>`): what an extension's Settings page shows. None: not set, or a board that has none.
    fn config_value(&self, _key: &str) -> Option<Value> {
        None
    }

    // Traces and telemetry (next-trace). Defaults say "nothing yet", so a board that hasn't these still builds.

    /// a thread's agent work as a waterfall (`GetTrace {thread}`); none when agents haven't worked in it. It's the
    /// newest page: core's last day of work in the thread. `trace_before` has the days before it.
    fn trace(&self, _thread: &str) -> Option<pb::WaterfallView> {
        None
    }
    /// the page of a thread's trace before `until_ms` (unix ms), as `GetTrace {thread, since, until}` gives it: the day
    /// of work up to then. A view asks for the page before the oldest it has as it's scrolled up to it.
    fn trace_before(&self, _thread: &str, _until_ms: i64) -> TracePage {
        TracePage::End
    }
    /// the traces list (`ListTraces {days}`): a row per thread agents worked in, running ones first
    fn traces(&self, _days: i32) -> pb::TracesView {
        pb::TracesView::default()
    }
    /// the telemetry board (`GetTelemetry {days, group_by}`): `group_by` is agent, model, harness, machine or total
    /// None: not here. `telemetry_problem` says whether it's on its way or core didn't answer.
    fn telemetry(&self, _days: i32, _group_by: &str) -> Option<pb::Telemetry> {
        None
    }
    /// why core's last answer for these days and grouping isn't in `telemetry`, in its words: with none there, it
    /// couldn't be loaded; with some, those are from an earlier read. None: it's here, or on its way (telemetry has
    /// changed, `telemetry_version()`, once it is). A board with no telemetry at all couldn't load it.
    fn telemetry_problem(&self, days: i32, group_by: &str) -> Option<String> {
        self.telemetry(days, group_by).is_none().then(|| "Couldn't load telemetry.".into())
    }
    /// goes up when what `telemetry` or `telemetry_problem` answer may have changed; the rest of the board changing
    /// doesn't move it where a board can tell (a live one)
    fn telemetry_version(&self) -> u64 {
        self.version()
    }
    /// asks core for these days and grouping again (the panel's Reload, and its minute's tick): what `telemetry` has
    /// stays until the answer
    fn reload_telemetry(&mut self, _days: i32, _group_by: &str) {}
    /// the telemetry board's panels, in order (`UpdateTelemetryLayout`); none: the default
    fn set_telemetry_layout(&mut self, _panels: Vec<pb::PanelPlace>) {}

    /// the workspace's workflows, not archived ones, by name (ListWorkflows)
    fn workflows(&self) -> Vec<Workflow> {
        Vec::new()
    }
    /// how far the workflows have got (ListWorkflows, when first asked for)
    fn workflows_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// Asks core for the workflows again, and what it wouldn't give of them (Try Again, Reload).
    fn reload_workflows(&mut self) {}
    /// a workflow by its name: its newest revision's file, its graph as core parsed it, and a draft's diff against the
    /// one that runs (GetWorkflow); None when there's none
    fn workflow(&self, _name: &str) -> Option<GetWorkflowResponse> {
        None
    }
    /// where its nodes sit on the canvas (GetWorkflowLayout): a node with no place there is laid out by the app
    fn workflow_layout(&self, _name: &str) -> Option<WorkflowLayout> {
        None
    }
    /// its runs, newest first: the last 50, each with its log, its event and its trace (ListWorkflowRuns)
    fn workflow_runs(&self, _name: &str) -> Vec<WorkflowRun> {
        Vec::new()
    }
    /// what its trigger saw, newest first: a week, the last 50, matched or not (ListWorkflowEvents)
    fn workflow_events(&self, _name: &str) -> Vec<WorkflowEvent> {
        Vec::new()
    }
    /// every kind of node with its ports, which a graph is drawn from (GetWorkflowSchema)
    fn workflow_schema(&self) -> WorkflowSchema {
        WorkflowSchema::default()
    }
    /// Switches a workflow on or off as you (Swift's list: a person's `SaveWorkflow` of its file with its `on` line
    /// set, at the revision read): `workflows()` shows it at once, core is told after. One core turns down is put back,
    /// unless it's been switched again since, and its line ("Couldn't switch canary off: …") waits in `take_refused`.
    fn switch_workflow(&mut self, _name: &str, _on: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// A dry run (`TestWorkflow`): what each step would do with the last event its trigger saw, nothing done. `on`:
    /// of the file as switching it would save it (Swift's switch-on summary); None: as it's saved. Its answer comes by
    /// the ticket (`tested`).
    fn test_workflow(&mut self, _name: &str, _on: Option<bool>) -> Result<u64, String> {
        Err(writes::CANT.into())
    }
    /// a dry run's answer, by its ticket: None while it's on its way; refused, what core sent (a 422's problems)
    fn tested(&self, _ticket: u64) -> Option<Result<workflow_writes::DryRun, workflow_writes::Refused>> {
        None
    }
    /// Deletes a workflow (`DeleteWorkflow`; Swift asks first): gone from `workflows()` at once; one core turns down
    /// (core deletes only an archived one, by the workspace's owners) comes back, its line in `take_refused`.
    fn delete_workflow(&mut self, _name: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }

    // ---- the workflow editor's (Swift's WorkflowEditor: Make, Test and Log over one workflow's file)

    /// A revision of a workflow's file (`GetWorkflow {workflow, revision}`): the one that runs, read beside an agent's
    /// draft. None until it's been read (asking for it reads it), or when there's none.
    fn workflow_revision(&self, _name: &str, _revision: i32) -> Option<GetWorkflowResponse> {
        None
    }
    /// A dry run of a file as typed, saved or not (`TestWorkflow {workflow, text}`; a new one's name is "new"): what
    /// each step would do with the last event its trigger saw, nothing done. Its answer by the ticket (`tested`).
    fn test_workflow_text(&mut self, _name: &str, _text: &str) -> Result<u64, String> {
        Err(writes::CANT.into())
    }
    /// A person's save (`SaveWorkflow {workflow, text, revision}`, revision 0 for a new one): saved, a file that says
    /// `on = true` runs as you. Not shown before core answers (the editor waits, as Swift's): its answer comes by the
    /// ticket (`saved`), and `workflows()` and `workflow()` have it after.
    fn save_workflow(&mut self, _name: &str, _text: &str, _revision: i32) -> Result<u64, String> {
        Err(writes::CANT.into())
    }
    /// Turns an agent's draft down (`RejectWorkflow {workflow, revision}`): it stays a revision, stops waiting, and its
    /// agent is told. Its answer by the ticket (`saved`).
    fn reject_workflow(&mut self, _name: &str, _revision: i32) -> Result<u64, String> {
        Err(writes::CANT.into())
    }
    /// A save's or a rejection's answer, by its ticket: the workflow as core has it after, or what core sent refusing
    /// it (a 422's problems, a 409's revision; `Refused::line` says it as Swift's editor does). None while it's on its
    /// way.
    fn saved(&self, _ticket: u64) -> Option<Result<Workflow, workflow_writes::Refused>> {
        None
    }

    // ---- files (next-files). A board without files has none.

    /// a thread's files, in its posts' order, each at the version its post attached, with their summaries in
    /// `linked.files` (ListThreadFiles)
    fn thread_files(&self, _thread: &str) -> ListThreadFilesResponse {
        ListThreadFilesResponse::default()
    }
    /// one file with every version, newest first (GetFile)
    fn file(&self, _id: &str) -> Option<File> {
        None
    }
    /// core said the file isn't there (or isn't yours), rather than not having answered yet (MB-1246)
    fn file_gone(&self, _id: &str) -> bool {
        false
    }
    /// dd-files: one file read again, so a later `file` has a version made since (an artifact panel's look every 30 s,
    /// ArtifactPanel.swift). A board whose files don't change by themselves has nothing to read.
    fn file_again(&self, _id: &str) {}
    /// a file's notes, in time order, those without a timecode last (ListNotes)
    fn notes(&self, _file: &str) -> Vec<Note> {
        vec![]
    }
    /// a note on a file, at a moment and a spot if it has them (CreateNote): the note as the board has it
    fn add_note(&mut self, _req: CreateNoteRequest) -> Option<Note> {
        None
    }
    /// resolves a note, or opens it again (UpdateNote)
    fn resolve_note(&mut self, _note: &str, _resolved: bool) -> Option<Note> {
        None
    }
    /// the posts a file is on, newest first, each with its thread (ListFilePosts)
    fn file_posts(&self, _file: &str) -> Vec<FilePost> {
        vec![]
    }
    /// a folder of the Mac's watched tree, from the list its node last sent; "" is the watched folder (GetFolder)
    fn folder(&self, _path: &str) -> Option<Folder> {
        None
    }
    /// where a rendition's bytes are on this Mac; None until they're here (a live board fetches its `url` into its
    /// cache in the background, then refreshes)
    fn media(&self, _rendition: &Rendition) -> Option<std::path::PathBuf> {
        None
    }
    /// `media`, at most `max_px` on its long side where the server makes such a copy (an image: `?w=`, snapped up to
    /// `files::WIDTHS` as Swift's `MediaCache` asks), else the original as `media` gives it. None while a fetch is under
    /// way, as `media`. For pictures drawn small (the Files list's thumbnails); the viewer, Save As and Share use `media`.
    fn media_sized(&self, rendition: &Rendition, _max_px: u32) -> Option<std::path::PathBuf> {
        self.media(rendition)
    }
    /// `media`, for a person waiting on it (Save As…): its fetch starts at once, even when as many as may be at once
    /// are under way already for the screens' asks (the list's thumbnails); still one fetch per rendition
    fn media_now(&self, rendition: &Rendition) -> Option<std::path::PathBuf> {
        self.media(rendition)
    }
    /// why a rendition's bytes aren't coming (Swift's words for the fetch that failed: "download failed", "The board
    /// isn't answering."); None while they're on their way, here, or never asked for. Save As… says it at once
    /// ("Couldn't save it: …") in place of waiting out its minute.
    fn media_problem(&self, _rendition: &Rendition) -> Option<String> {
        None
    }
    /// how many of a rendition's bytes are on this Mac so far while its fetch is under way; None when no fetch is
    /// (here, failed, or not asked for). It moves without the board's version: Save As… reads it on its own timer, and
    /// gives up only once it hasn't moved for a minute.
    fn media_progress(&self, _rendition: &Rendition) -> Option<u64> {
        None
    }
    /// dd-files (VEL-120): a rendition's failed fetch forgotten, so the next ask fetches it again at once (a file
    /// card's Retry), not once its words have stood a while. A board that fetches nothing has nothing to forget.
    fn media_again(&self, _rendition: &Rendition) {}
    /// Files' Delete from Board… (DeleteFile; file_writes.rs): the file, every version and note, gone at once from the
    /// files lists and from posts' files, then core; the Mac's own file isn't touched. One core turns down is put back,
    /// and its line ("Couldn't delete it: …") waits in `take_refused`. An Err: nothing changed or sent.
    fn delete_file(&mut self, _file: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Files' Share to a Channel… (CreatePost): the file at `version` (the latest when None) with the words, shown at
    /// once in that channel, then core. One core turns down is taken back, and its line
    /// ("Couldn't share it: …") waits in `take_refused`. An Err: nothing changed or sent.
    fn share_file(&mut self, _file: &str, _version: Option<&str>, _channel: &str, _text: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Files' Republish from the Mac and Render a Fresh Preview (CreateJob; file_writes.rs): asks a machine for work,
    /// a `kind` with its `params` (Swift's `createRequest`: `publish {path}`, `resolve_render {timeline}`). Nothing shows
    /// for it here; one core turns down says why ("Couldn't ask the Mac: …") in `take_refused`. An Err: nothing sent.
    fn create_request(&mut self, _kind: &str, _params: Value) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// A file's address as a browser opens it (Files' Open in Browser; Swift's `api.url`): one of core's own paths
    /// (`/media/…`) on the board's address, a whole one as it is. None: a path, and no address to put it on.
    fn web_url(&self, url: &str) -> Option<String> {
        file_writes::absolute(&self.connection().board, url)
    }
    // dd-panes
    /// What agents changed on this Mac's screen since the last take (open_pane, close_pane: core's `layout.updated`
    /// for this device, arranged.rs), oldest first, each taken once. Only what the person lets them (Settings ›
    /// "Let agents arrange my panes", and who's blocked).
    fn take_arranged(&mut self) -> Vec<arranged::Arranged> {
        Vec::new()
    }
    /// A panel an agent opened (`spec`, as `take_arranged` gave it) was closed here: it goes from this device's layout
    /// in core too (UpdatePaneLayout), so the agent's read_pane_layout doesn't list it.
    fn arranged_closed(&mut self, _spec: &serde_json::Map<String, Value>) {}
    /// VEL-103: this device's own panels as core's layout (`root`, the front tab's tree: the app's layout_bridge), saved
    /// to core as Swift's LayoutSync saves, at the version read. False: not taken (core's layout not read yet, writes
    /// held, or a board with no layouts), so the app tries again.
    fn save_layout(&mut self, _root: Value) -> bool {
        false
    }
    // dd-panes implements (the live board's CreatePane, under the client's write guard)
    /// Asks core to open an extension's pane as a layout says it (Swift's PaneLayout.Spec: `{extension, open, target}`),
    /// for a panel that shows one no pane the board lists matches yet, as Swift's pane panel asks once it's shown. The
    /// pane comes in `panes()` once it opens. An Err: nothing sent, and why.
    fn open_pane(&mut self, _spec: &serde_json::Map<String, Value>) -> Result<(), String> {
        Err("This board can't open a pane.".into())
    }
    // dd-panes
    /// Opens the shell an agent's layout pane asks for (`{terminal: {kind: shell, machine, folder?, command?, driver},
    /// ref}`), signed by this Mac's device as `open_terminal` opens one, with that agent let type in it for an hour (signed
    /// too): once per pane while the app runs. Err at once when it can't (writes held, the device isn't in, it isn't an
    /// agent's shell); a failure later is `open_problem`'s.
    fn open_agent_shell(&mut self, _spec: &serde_json::Map<String, Value>) -> Result<(), String> {
        Err("This board opens no terminals.".into())
    }
    /// The terminal an agent's shell pane opened as, once core has answered.
    fn agent_shell(&self, _spec: &serde_json::Map<String, Value>) -> Option<String> {
        None
    }
    /// Your "Let agents arrange my panes" (`app.panes.agents`), as this device reads it: unset is on.
    fn panes_agents(&self) -> bool {
        true
    }

    // dd-tasks
    /// A task's own thread, made the first time it's asked for (DiscussTask; tasks.rs): its id. Only the first comment
    /// asks (a post sent to `tasks::task_thread`), never opening the card. An Err: core's words, nothing made.
    fn discuss_task(&mut self, _task: &str) -> Result<String, String> {
        Err(writes::CANT.into())
    }
    // dd-notify
    /// Core's inbox (ListInbox), item by item, newest first: why each is there, read or not, whether it notifies you
    /// (notify.rs). None until core has first answered, so the first banners' look waits for it.
    fn inbox_items(&self) -> Option<Vec<notify::Item>> {
        None
    }
    /// Asked of you (ListAsked): agents' questions and requests, and posts that name you, oldest first
    fn asked_items(&self) -> Vec<notify::Item> {
        Vec::new()
    }
    /// Needs you's posts (ListNeedsYou), newest first: decisions put to you, stuck and offline runs
    fn needs_items(&self) -> Vec<notify::Item> {
        Vec::new()
    }
    /// Needs you's records (ListNeedRecords), newest first: blocked, failed, and done until seen. None until core has
    /// first answered, so a launch's first banners' look waits for it.
    fn need_records(&self) -> Option<Vec<notify::Record>> {
        None
    }
    /// Takes a post off Needs you and Asked of you (ClearNeedsYou {post, reason}): complete (dealt with elsewhere) or
    /// `dismissed` (taken off without acting), as a Needs you banner's Mark Complete and Dismiss do. It leaves both at
    /// once, then core; one core turns down is put back, and its line waits in `take_refused`. An Err: nothing sent.
    fn clear_needs_you(&mut self, _post: &str, _dismissed: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }


    // dd-files
    /// Starts a reply's file going up at once, for a post in `thread` (VEL-84; Uploader.swift's `start`, as its chip is
    /// added): its ticket for `upload_state`. None: this board takes the files only as the reply is sent (the fixture).
    fn start_upload(&mut self, _thread: &str, _file: &Attachment) -> Option<u64> {
        None
    }
    /// How a started upload is going; None for a ticket this board never gave (or has let go of, once sent).
    fn upload_state(&self, _ticket: u64) -> Option<UploadState> {
        None
    }
    /// Its chip's gone: it stops, and nothing's made of it (MB-889).
    fn cancel_upload(&mut self, _ticket: u64) {}
    /// `send`, the files' uploads started already (`tickets`, in `out.files`' order, every one done): the post names
    /// the files they made. A board that starts none sends as `send` does.
    fn send_uploaded(&mut self, thread: &str, out: Outgoing, _tickets: &[u64]) -> Result<Post, SendError> {
        self.send(thread, out)
    }


    // dd-posts (VEL-83; posts.rs): answering a decision, and your own posts' Edit… and Delete. Each shows at once and
    // core is told after; one core turns down is put back, its line in `take_refused`. An Err: nothing changed or sent.

    /// whether a post is yours, for its Edit… and Delete (by handle here; a live board knows your id)
    fn is_mine(&self, post: &Post) -> bool {
        posts::is_mine(post, &self.me(), None)
    }
    /// Answers a post's open decision with an option (from 1) or your own words (AnswerDecision, Swift's `answer`):
    /// answered by you at once, then core's decision in its place and your answer posted as your reply
    fn answer_ask(&mut self, _post: &str, _choice: Option<i32>, _text: Option<&str>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// MB-944: why core turned down your answer to `post`'s ask, shown on its card (the tap lost the race with its
    /// close); None: nothing turned down
    fn answer_refused(&self, _post: &str) -> Option<String> {
        None
    }
    /// Your post's words changed (UpdatePost, Swift's `edit`: its first text block, its other blocks kept)
    fn edit_post(&mut self, _post: &str, _text: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Your post deleted (DeletePost), gone from its thread at once; asked first by the window ("Delete this post?")
    fn delete_post(&mut self, _post: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }

    /// Someone's profile, by handle (GetProfile; profiles.rs): who they are, their posts you can see, newest first, and
    /// where they post most. None while it loads (asked the first time), or for no one by that handle.
    fn member_profile(&self, _handle: &str) -> Option<pb::GetProfileResponse> {
        None
    }
    /// The posts about a task outside its own thread (ListPosts {task, elsewhere}; tasks.rs), newest first, a page,
    /// each with its thread's title: the card's Posts. None while it loads (asked the first time).
    fn task_posts(&self, _task: &str) -> Option<Vec<(Post, String)>> {
        None
    }

    /// A permission card's Approve, signed by this device (ApprovePermission, `permission.add`), or its Not now
    /// (DeclinePermission, unsigned), as Swift's PermissionCard. A session question's option is `answer_ask`'s.
    fn decide_permission(&mut self, _post: &str, _approve: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Whether this Mac can sign a permission's Approve (DeviceKey.available): false, its card says so in place of
    /// Approve and Not now (`posts::NO_KEY`), as Swift's PermissionCard. A board that signs nothing (the fixture): true.
    fn signs(&self) -> bool {
        true
    }

    // dd-calls (VEL-109; calls.rs, call_room.rs): calls as the Swift app's CallStore keeps them. Each act shows here at
    // once and core is told after (StartCall, JoinCall, LeaveCall, UpdateCallMember, InviteCall, ShowCall, EndCall);
    // one core turns down changes nothing here, and its line ("Couldn't join the call: …") waits in `take_refused`.

    /// What this board knows of calls: each thread's live one, this device's, the ended ones seen. None: a board
    /// without calls (`calls::NOT_ON_BOARD`).
    fn calls(&self) -> Option<calls::CallStore> {
        None
    }
    /// Start a Call… in a thread, with these agents (`mem_N`, at most 8; none: just you): StartCall, then JoinCall
    /// once its node takes it, and its panel comes forward (`take_call_open`). Your own call there comes forward
    /// instead; a thread's live call is joined instead (core's 409 too); the call you're in elsewhere is left once this
    /// one has started. An Err: nothing asked (no such thread, too many agents).
    fn start_call(&mut self, _thread: &str, _agents: &[String]) -> Result<(), String> {
        Err(calls::NOT_ON_BOARD.into())
    }
    /// JoinCall, from its card, the bar or ⇧⌘H: then it's this device's call, and its panel comes forward. The call
    /// you're in elsewhere is left once core has said yes.
    fn join_call(&mut self, _call: &str) -> Result<(), String> {
        Err(calls::NOT_ON_BOARD.into())
    }
    /// LeaveCall: the call goes from here at once, whatever core answers.
    fn leave_call(&mut self) {}
    /// Your mic off or on in this device's call, for everyone (UpdateCallMember `muted`); the call's pane is told by
    /// its view (`CallFeed::set_muted`).
    fn set_call_muted(&mut self, _on: bool) {}
    /// Your hand up or down (UpdateCallMember `hand`).
    fn set_call_hand(&mut self, _up: bool) {}
    /// InviteCall: agents (`mem_N`) into this device's call. One finishing a run joins when it ends, unless `force`
    /// (Force Invite): its run stops as your Stop would, and it's brought in then.
    fn invite_to_call(&mut self, _agents: &[String], _force: bool) -> Result<(), String> {
        Err(calls::NOT_IN_CALL.into())
    }
    /// ShowCall: blocks shown in this device's call, under your face, and posted in its thread with `text` (core
    /// writes a line naming you without). "Shown in the call" comes in `take_call_notice` once core has it.
    fn show_in_call(&mut self, _blocks: Vec<pb::Block>, _text: Option<&str>) -> Result<(), String> {
        Err(calls::NOT_IN_CALL.into())
    }
    /// EndCall: for everyone in it.
    fn end_call(&mut self) -> Result<(), String> {
        Err(calls::NOT_IN_CALL.into())
    }
    /// A thread was opened: its live call as core has it now (ListCalls {thread, live}), for one no event has told of.
    fn refresh_thread_call(&mut self, _thread: &str) {}
    /// A card's call from before this run: GetCall, once a run (in `calls()` when it comes).
    fn load_call(&self, _call: &str) {}
    /// The call whose panel should come forward now (Swift's `opener`), once.
    fn take_call_open(&mut self) -> Option<String> {
        None
    }
    /// A line to show once ("Shown in the call").
    fn take_call_notice(&mut self) -> Option<String> {
        None
    }
    /// The pane of this device's call, as the call view draws it: only for a call started or joined here
    /// (`CallStore::may_open`), once its node has opened it (the live board's CreatePane with `call`, asked the first
    /// time). None meanwhile.
    fn call_feed(&self, _call: &str) -> Option<std::sync::Arc<dyn CallFeed>> {
        None
    }
    /// What makes a call pane's feed from what its node answered: next-call's media, given once by the app.
    fn set_call_media(&mut self, _make: MakeFeed) {}
    /// Share Screen or Window… in this device's call (call-video.md): macOS's own picker (one display or one window),
    /// then StartCallShare, its frames up this device's call pane while the red Sharing pill is on. A screen of yours
    /// shared already stops first. An Err at once: not in a call, or no sharing here (`calls::SHARE_NOT_HERE`).
    fn share_screen(&mut self) -> Result<(), String> {
        Err(calls::SHARE_NOT_HERE.into())
    }
    /// Share Camera: this Mac's camera, the same way.
    fn share_camera(&mut self) -> Result<(), String> {
        Err(calls::SHARE_NOT_HERE.into())
    }
    /// Stops one of your shares (StopCallShare): here at once.
    fn stop_share(&mut self, _share: &str) {}
    /// Stop Sharing: every one of yours, at once (the pill, ⇧S).
    fn stop_sharing(&mut self) {}

    // dd-chips (VEL-102; secrets.rs): secrets' chips in posts, as SecretChips.swift

    /// The chip of secret `name` in post `post`, as it is now: hidden until it's asked for.
    fn secret_chip(&self, _post: &str, _name: &str) -> secrets::Chip {
        secrets::Chip::default()
    }
    /// Asks for its value (a click, or V on the selected post): this device signs the ask, a machine holding it seals
    /// the value to a key made for this one reveal, and the chip shows it for 30 s, or says why not. Asking at once.
    fn reveal_secret(&self, _post: &str, _name: &str) {}
    /// Hidden again, its value let go: that chip, or each of the post's (`name` None).
    fn hide_secret(&self, _post: &str, _name: Option<&str>) {}
    /// The value that chip shows, marked Copied; None while it isn't shown.
    fn copy_secret(&self, _post: &str, _name: &str) -> Option<String> {
        None
    }
    /// Some chip is asking or showing a value: a view with chips draws again as they change by themselves.
    fn secrets_busy(&self) -> bool {
        false
    }

    // dd-posts (VEL-101; post_tasks.rs): Link to Task… and Unlink, as LinkTask.swift

    /// core's tasks for a post, best first, each saying why (SuggestTasks): None while they're coming (asked the first
    /// time). A board that can't suggest: none.
    fn task_suggestions(&self, _post: &str) -> Option<Vec<post_tasks::Suggestion>> {
        Some(vec![])
    }
    /// Gives the post a task, by its id or ref (LinkPost): its chip shows with core's answer; one core turns down says
    /// so in `take_refused` ("Couldn't link to VEL-12: …"). An Err: not sent, and why.
    fn link_post(&mut self, _post: &str, _task: &str) -> Result<(), String> {
        Err(post_tasks::NOT_HERE.into())
    }
    /// Takes a task the post was given off it (UnlinkPost); its words' own stay (`post_tasks::unlinkable`).
    fn unlink_post(&mut self, _post: &str, _task: &str) -> Result<(), String> {
        Err(post_tasks::NOT_HERE.into())
    }

    // dd-tasks (VEL-104; thread_writes.rs): a thread's Rename…, Archive and Unarchive, Stop Auto-Sync and Stop the
    // Agent Working Here. Each shows at once and core is told after; one core turns down is put back, its line in
    // `take_refused`. An Err: nothing changed or sent, and the words say why.

    /// Next's inner name for [`Board::channel`] (VEL-186)
    fn thread_info(&self, thread: &str) -> Option<Thread> {
        self.channel(thread)
    }
    /// Whether you started it: its Rename… is yours (a live board knows your id too)
    fn started_it(&self, t: &Thread) -> bool {
        thread_writes::started_by(t, &self.me(), None)
    }
    /// Whether you can archive and unarchive threads: a person in the workspace, not a guest (core's rule)
    fn can_archive(&self) -> bool {
        true
    }
    /// Its new title (UpdateThread), trimmed; only whoever started it, while it's open and not a task's thread
    fn rename_thread(&mut self, thread: &str, title: &str) -> Result<(), String> {
        self.rename_channel(thread, title)
    }
    /// Archived (ArchiveThread; `archive` false: RestoreThread, open again), marked by you at once
    fn archive_thread(&mut self, thread: &str, archive: bool) -> Result<(), String> {
        if archive { self.archive_channel(thread) } else { self.restore_channel(thread) }
    }
    /// Its auto-sync stopped (DeleteSync), its folder line gone at once; what it posted stays
    fn stop_sync(&mut self, _thread: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// The agent at work in it stopped (StopRun on its running run); none: `thread_writes::NO_AGENT`
    fn stop_agent(&mut self, _thread: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// VEL-145: one run's Stop (StopRun {run}), its row saying "Stopping…" at once
    fn stop_run(&mut self, _thread: &str, _run: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// A Needs you record off it at the version shown (Mark Complete or Dismiss on its row): a done one seen
    /// (AcknowledgeNeedRecord), else dismissed (DismissNeedRecord); off `need_records` at once
    fn clear_record(&mut self, _record: &str, _version: i64, _done: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Asks for a channel's oldest unread post that @mentions you (ListUnreadMentions {channel}): what it comes to waits
    /// in `take_mention`, by the channel
    fn find_mention(&mut self, _channel: &str) {}
    /// What a find for `thread`'s (or a channel's) next mention came to, once: the post, none left, or core's words;
    /// None while it's on its way (or nothing was asked)
    fn take_mention(&mut self, _thread: &str) -> Option<thread_writes::Found> {
        None
    }
    /// Asks for the posts behind a channel's sidebar badge (VEL-200): its unread mentions of you (`mentions`, the red
    /// @N), else its new posts (the blue N); newest first, at most ALERT_ROWS + 1
    fn find_alerts(&mut self, _channel: &str, _mentions: bool) {}
    /// What that came to, once; None while it's on its way (or nothing was asked)
    fn take_alerts(&mut self, _channel: &str) -> Option<thread_writes::Alerts> {
        None
    }
    /// Closes an open task as done, not needed or a duplicate (TransitionTask {task, to: done, outcome, duplicate_of};
    /// task_close.rs), shown closed at once
    fn close_task(&mut self, _task: &str, _how: task_close::TaskClose) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Deletes a task for good (DeleteTask), gone at once; asked first by the window
    fn delete_task(&mut self, _task: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Whether you can delete tasks: the workspace's owners and admins (core's rule; others don't see Delete…)
    fn can_delete_tasks(&self) -> bool {
        false
    }
    /// Moves a task to another project (by key), under one of its epics or none (MoveTask; task_close.rs): off its
    /// board at once
    fn move_to_project(&mut self, _task: &str, _project: &str, _epic: Option<&str>) -> Result<(), String> {
        Err(writes::CANT.into())
    }

    // dd-tasks (VEL-104): a channel's menu; its groups are above

    /// A channel's new name (UpdateChannel), trimmed: whoever made it, the workspace's owners and admins; not a DM's
    fn rename_channel(&mut self, _channel: &str, _name: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Archived (ArchiveChannel): read-only until a person restores it; marked by you at once
    fn archive_channel(&mut self, _channel: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Open again (RestoreChannel)
    fn restore_channel(&mut self, _channel: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Every post in it read (UpdateChannelReadState, through its newest)
    fn read_channel(&mut self, _channel: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// A project archived (ArchiveProject; `archive` false: RestoreProject), at once; asked first by the window
    /// (project_writes.rs)
    fn archive_project(&mut self, _key: &str, _archive: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// A project's Auto mode on or off (UpdateProject `auto`), at once
    fn set_project_auto(&mut self, _key: &str, _on: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// The open initiatives in their order (ListInitiatives), that the Roadmap puts projects under (next-projects
    /// roadmap.rs); none until they've come
    fn initiatives(&self) -> Vec<pb::Initiative> {
        vec![]
    }
    /// A run by its id, for its link (thread_writes::run_link): one of the recent runs, else as core says once asked
    /// (GetRun). None while it's being asked; Err: core can't show it
    fn run_place(&self, id: &str) -> Option<Result<pb::Run, String>> {
        Some(self.recent_runs().into_iter().find(|r| r.id == id).ok_or_else(|| thread_writes::RUN_GONE.to_string()))
    }
    /// How the last read of your pins went (ListPostPins): Failed keeps the pins already here, under Pinned's stale
    /// banner
    fn pins_load(&self) -> ListLoad {
        ListLoad::Loaded
    }
    /// Your pins read again (Pinned's Retry)
    fn reload_pins(&mut self) {}
    // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
    /// Approvals waiting on you, and those this device decided until they're dismissed, newest first (ListApprovals,
    /// approval.created and approval.updated; Swift's shownApprovals): Needs you's cards. A member who isn't an owner
    /// has none
    fn approvals(&self) -> Vec<approvals::Approval> {
        vec![]
    }
    /// How many of them are open, for the badge (approvalsWaiting)
    fn approvals_waiting(&self) -> usize {
        0
    }
    /// One card as it is here (a banner's, its sheet's), read again from core when it isn't (GetApproval)
    fn approval(&self, id: &str) -> Option<approvals::Approval> {
        self.approvals().into_iter().find(|a| a.id == id)
    }
    /// Approve: refused in words when it can't be (`Approval::refusal`), else the owner's check (Touch ID or the
    /// password), then signed by this Mac's device (ApproveApproval). Shown decided once core says so; a refusal comes
    /// back as a line (`take_refused`)
    fn approve_approval(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Deny, unsigned and unasked (DenyApproval)
    fn deny_approval(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// A decided card off the list here, once read
    fn dismiss_approval(&mut self, _id: &str) {}
    /// Let a waiting device in: the owner's check, then `device.join` signed by this Mac (JoinDevice)
    fn let_in_device(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Not mine: the owner's check, then a waiting device off your list, unsigned (DeleteDevice), and its own sign-in
    /// ended when it has one (DeleteApp), as Swift's remove
    fn not_my_device(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Your devices read again (the let-in sheet asks as it opens)
    fn reload_devices(&mut self) {}
    /// Whether your devices have been read since the sheet asked (LetInSheet's `loaded`)
    fn devices_loaded(&self) -> bool {
        true
    }
    /// VEL-105 step 2: Pair a Device's code made (CreatePairing); it comes as `pairing`, a refusal there too
    fn make_pairing(&mut self) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// The code made last: None until one's asked for and core has answered; Err: core's words
    fn pairing(&self) -> Option<Result<account::Pairing, String>> {
        None
    }
    /// Remove a device: the owner's check, then LeaveDevice signed by this Mac for one that's in or DeleteDevice for
    /// one that isn't, and its own sign-in ended (DeleteApp) when it has one; a refusal comes back as a line
    fn remove_device(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Sign Out on another app (DeleteApp), at once; a refusal comes back as a line
    fn sign_out_app(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Sign Out of this Mac: Next forgets its token and signs out of the board (`signed_out`); its device key stays
    fn sign_out_here(&mut self) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Your profile picture from the image file at `path`, as an upright JPEG no bigger than 1024 px (UpdateAvatar;
    /// ProfilePicture.jpeg); core keeps it as a 512 px square. A file that isn't a picture says so, at once
    fn set_avatar(&mut self, _path: &std::path::Path) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Your profile picture taken off (DeleteAvatar): your initials again
    fn remove_avatar(&mut self) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// VEL-105 step 4: the agents held back from your panes (`app.panes.blocked`), as core reads them
    fn panes_blocked(&self) -> Vec<String> {
        vec![]
    }
    /// An extension added to every machine (None) or these (InstallExtension), or taken off them (UninstallExtension):
    /// shown once core says so, a refusal as a line
    fn change_extension(&mut self, _id: &str, _change: agents_writes::Change) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// VEL-189: one from the marketplace into the workspace's catalogue (CreateExtension), then onto every machine (None)
    /// or these; where it's got to is `extension_change`, by its id
    fn install_from_market(&mut self, _card: &marketplace::Card, _machines: Option<Vec<String>>, _allow_unverified: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Sign in to an extension or an MCP server (CreateSignIn): its answer comes as `sign_in`
    fn start_sign_in(&mut self, _id: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// The last sign-in started and where it got to, by the extension's id; Err: core's words
    fn sign_in(&self) -> Option<(String, Result<agents_writes::SignIn, String>)> {
        None
    }
    /// EXT-197: sign in to one of an extension's forms on its machine (CreateSignIn with `form` and `label`; `start`: Sign
    /// in yourself's page): where it gets to comes as `form_sign_in`
    /// MB-1190: `post`, the command's card it was opened for, which core moves as the sign-in goes
    fn start_form_sign_in(&mut self, _ext: &str, _machine: &str, _form: &str, _label: &str, _start: Option<&str>, _post: Option<&str>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// That sign-in read again (GetSignIn), while it isn't finished
    fn follow_form_sign_in(&mut self, _id: &str) {}
    /// Its code, or Sign in yourself's Save (`agents_writes::SAVE`): AnswerSignIn
    fn answer_form_sign_in(&mut self, _id: &str, _code: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Where the last form's sign-in got to; Err: core turned it down
    fn form_sign_in(&self) -> Option<Result<agents_writes::FormSignIn, String>> {
        None
    }
    /// MB-1052: a sign-in's go link, by its hash, to open in your browser (OpenSignIn): its link with a one-time key comes
    /// as `opening_sign_in`
    fn open_sign_in(&mut self, _hash: &str) {}
    /// The last one asked for, by its hash, and where it got to
    fn opening_sign_in(&self) -> Option<(String, agents_writes::Opening)> {
        None
    }
    /// MB-1056: a sign-in a post names, as core last summed it up (`Linked.sign_ins`), for its card
    fn sign_in_summary(&self, _id: &str) -> Option<pb::SignInSummary> {
        None
    }
    // ---- end of step 1
    //
    // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
    /// Approves a machine's key by the fingerprint the person compared with what the machine shows (`ApproveMachine
    /// {machine, fingerprint}`, Swift's MachinesSection.approve), `machine` its id or name. Once core says yes, this Mac
    /// trusts the key to seal terminals to only if the key core answers with has that fingerprint; what it came to waits
    /// in `take_security_said`. An Err: not known here, nothing sent.
    fn approve_machine_key(&mut self, _machine: &str, _fingerprint: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Turns a machine's key down (`RejectMachine {machine}`): nothing is sealed to it.
    fn turn_down_machine_key(&mut self, _machine: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// The machines' keys read again (Swift reads them each time the page shows)
    fn reload_machine_keys(&mut self) {}
    /// A vault item's own page (`GetSecret`, its log 200 long): who can use it, the machines that can open it, its
    /// versions and log, never a value. None until it's read (the first ask reads it); Err: core's words.
    fn vault_item(&self, _name: &str) -> Option<Result<pb::Secret, String>> {
        None
    }
    /// An item's page read again
    fn reload_vault_item(&mut self, _name: &str) {}
    /// Takes one member's access to an item away (`UpdateSecret {secret, accessRemove: [handle]}`); the page is read
    /// again once core says yes.
    fn remove_vault_access(&mut self, _name: &str, _handle: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Revokes an item for everyone (`RevokeSecret {secret}`): its answer says which files it's still in.
    fn revoke_secret(&mut self, _name: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// What the page's last write came to, once each (security.rs `Said`)
    fn take_security_said(&mut self) -> Option<security::Said> {
        None
    }
    /// one of the page's writes is on its way
    fn security_busy(&self) -> bool {
        false
    }
    // ---- end of step 3
    //
    // ---- VEL-105 step 4: Settings' New Secret… (next-settings mcp_form.rs)
    /// What the store of `name` came to, the first not yet taken, leaving every other name's: each window takes only
    /// the stores it started (Settings' New Secret…, the main window's secret form), so neither takes the other's.
    fn take_secret_stored_named(&mut self, _name: &str) -> Option<vault::SecretStored> {
        None
    }
    //
    // ---- VEL-105 step 5: Settings' odds and ends (dd-notify)
    /// Whether this device shows the same panes as your other devices that share (`UpdateDevice {device, changes:
    /// {shares}, updateMask: "shares"}`, Swift's `sharePanes`): shown at once, core told after, then this device's layout
    /// read again (core moves it to the shared one, or its own). One core turns down is put back, its line
    /// (`SHARE_PANES_REFUSED`: …) waiting in `take_refused`. Err: core doesn't list this device yet, or writes are held.
    fn share_panes(&mut self, _on: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Where this Mac keeps images' copies and downloaded files (Swift's MediaCache: Caches' `images`, Application
    /// Support's `offline`), for Settings › Advanced › Storage to measure and clear; None: this board keeps neither.
    fn media_folders(&self) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        None
    }
    /// Settings › Storage emptied the images' folder (and with `offline`, the downloads'): what this board knew of
    /// them goes too, so the next ask fetches again.
    fn forget_media(&mut self, _offline: bool) {}
    //
    // ---- VEL-105 step 6: Profiles (dd-notify)
    /// Your own description (UpdateMe {changes: {description}, updateMask: "description"}; ProfileView's editor): empty
    /// clears it; more than 600 characters is refused here. Your profile is read again once core has it; a refusal
    /// comes as a line (`profiles::DESCRIPTION_REFUSED`: …).
    fn set_description(&mut self, _text: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Their next page of posts under the ones shown (GetProfile {page: {after}}; ProfileView's Older posts): nothing
    /// when core said there are no more, or a page is on its way.
    fn older_posts(&mut self, _handle: &str) -> Result<(), String> {
        Ok(())
    }
    //
    // ---- VEL-105 step 5b, dd-termapp: Settings › Terminals › Open terminals in (terminal_apps.rs)
    /// Where terminals can open on this Mac: Pointman's own pane first, then each terminal app installed here, in the
    /// Mac's order (TerminalApps.swift: the `allCases` that are installed). A board that can't ask macOS: the pane only.
    fn terminal_apps(&self) -> Vec<TerminalApp> {
        vec![TerminalApp::Pointman]
    }
    /// Where terminals opened from here open: Settings' pick, the settings file's `[terminal] app` word, which the app
    /// hands the board at launch and whenever it changes. One not installed (any more) opens in the pane.
    fn set_terminal_app(&mut self, _picked: &str) {}
    /// A terminal opened from here in your own terminal app (`pointman attach` there): which app, and whether attach has
    /// connected. None: in Pointman's own pane, or not opened here.
    fn terminal_outside(&self, _id: &str) -> Option<terminal_apps::Outside> {
        None
    }
    /// Brings that app's window forward (its pane's "In Ghostty ↗").
    fn bring_outside_forward(&self, _id: &str) {}
    /// Closes it there and at its node: closing either closes both (its pane's Close).
    fn close_outside(&self, _id: &str) {}
    // ---- end of step 5b
    //
    // ---- VEL-105 step 6b: an agent's settings on its profile (dd-notify, agent_profiles.rs)
    /// Its settings (GetAgent), asked the first time; None until core answers. Missing: not in the registry (a 404),
    /// so its profile shows no agent sections; a board without agents says so for everyone.
    fn agent_settings(&self, _handle: &str) -> Option<agent_profiles::AgentRead> {
        Some(agent_profiles::AgentRead::Missing)
    }
    /// Ask core for them again (Try Again).
    fn reload_agent(&mut self, _handle: &str) {}
    /// The workspace's notes for it (UpdateAgent {changes: {notes}, updateMask: "notes"}), owners and admins: trimmed,
    /// empty clears them, more than 4000 characters refused here; its settings are core's answer. A refusal comes as a
    /// line (`agent_profiles::NOTES_REFUSED`: …).
    fn set_agent_notes(&mut self, _handle: &str, _text: &str) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Give it one of the workspace's extensions, or a claude.ai connector, or take one away (GrantAgentExtension,
    /// RevokeAgentExtension), owners and admins; the extensions and its settings read again once core has it. A refusal
    /// comes as a line (`agent_profiles::NOT_THROUGH`: …).
    fn grant_extension(&mut self, _handle: &str, _id: &str, _add: bool) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Edit how it runs (UpdateAgent, the mask naming each change), owners and admins: its settings are core's answer.
    /// A refusal comes as a line (`agent_profiles::NOTES_REFUSED`: …).
    fn update_agent(&mut self, _handle: &str, _changes: &agent_profiles::AgentChanges) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    //
    // ---- VEL-105 step 7, dd-machines: Machines' Fix (health_fix.rs)
    /// Fixes these parts (a row's Update, Sign in or Restart, or Fix all): one FixHealth for everything each needs, then
    /// each job followed until it's done (GetJob every 2 s, up to 5 min). Each row says what it's doing at once
    /// (`fix_progress`); a sign-in's page waits in `take_fix_link`. A part being fixed already isn't asked again, and
    /// what core says no to shows on the rows. Err: nothing sent (writes held, or a board that fixes nothing).
    fn fix_health(&mut self, _fixes: Vec<health_fix::Fix>) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// The fixes under way or over, by their row's key (`health_fix::key`): what each row says in place of its line
    fn fix_progress(&self) -> std::collections::HashMap<String, health_fix::Progress> {
        std::collections::HashMap::new()
    }
    /// A sign-in's page to open, once each
    fn take_fix_link(&mut self) -> Option<String> {
        None
    }
    /// Check now (CheckHealth): every machine looks at its parts again, and they're read again 8 s later
    fn check_health(&mut self) -> Result<(), String> {
        Err(writes::CANT.into())
    }
    /// Check now is under way
    fn checking_health(&self) -> bool {
        false
    }
    // ---- end of step 7
}

/// VEL-105 step 5: Settings › Storage's clearing (Swift's `MediaCache.clear`): every file in `dir` goes, not its folders
/// and not one being written aside (`.<name>.part-…`); a folder that isn't there is empty already. The first file that
/// won't go says why.
pub fn clear_folder(dir: &std::path::Path) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    let mut first: Option<String> = None;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if let Err(err) = std::fs::remove_file(e.path()) {
            first.get_or_insert(format!("{name}: {err}"));
        }
    }
    first.map_or(Ok(()), Err)
}

/// VEL-105 step 5: what a Share panes change core turned down says first (Swift's notice)
pub const SHARE_PANES_REFUSED: &str = "Couldn't change that";

/// The fixture's `app.sidebar.items`: every row Next's sidebar has (Next's own `traces`, `files`, `terminals` and
/// `project_boards` among Swift's), so the screens' tests find their rows.
pub const FIXTURE_SIDEBAR: [&str; 13] =
    ["today", "inbox", "needs_you", "pinned", "traces", "usage", "project_boards", "files", "workflows", "terminals", "machines", "projects", "board"];

pub struct FixtureBoard {
    groups: Vec<Group>,
    projects: Vec<Project>,
    members: Vec<Member>,
    channels: Vec<Channel>,
    posts: Vec<(String, std::sync::Arc<Vec<Post>>)>,
    tasks: Vec<Task>,
    epics: Vec<Epic>,
    sprints: Vec<Sprint>,
    context: Vec<(String, ListPostsResponse)>, // (thread id, its activity and linked)
    next_post: u64,
    /// VEL-160: the threads waiting on you (Needs you, Today's Waiting on you), kept as core keeps them: reading a
    /// thread leaves them; answering its decision takes it off. None: the threads with a mention, as the fixture's made
    needs: Option<Vec<String>>,
    /// the telemetry board's layout once it's been changed
    layout: Option<Vec<pb::PanelPlace>>,
    /// when the fixture was made: its live trace is live from then
    made: i64,
    files: files::Fixture,
    /// the files replies took: (the post, the file, its bytes)
    uploads: Vec<(String, Attachment, Vec<u8>)>,
    /// the commands run (`run_command`): (its name, the rest of its line, its thread)
    pub runs: Vec<(String, String, Option<String>)>,
    /// MB-1190: the cards cancelled (`cancel_command`), by post
    pub cancelled: Vec<String>,
    /// MB-1190: `run_form_command`'s next answer is this refusal
    pub refuse_command: Option<String>,
    /// your `app.links.open`
    pub links_open: LinksOpen,
    /// your `app.today.sections`
    pub today_sections: Vec<String>,
    /// your `app.sidebar.items`: every row Next's sidebar has, in the order it had them before it read the setting
    pub sidebar_items: Vec<String>,
    /// your todos and what's been done on Today (today.rs)
    pub today: today::TodayFixture,
    /// this device's `shares` (None: core doesn't list it)
    pub shares_panes: Option<bool>,
    /// VEL-105 step 5: the images' and downloads' folders Settings › Storage measures and clears (tests); None: none
    pub media_folders: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// your `app.panes.terminal.*`
    pub terminal_config: TerminalConfig,
    /// your `app.panes.bar`, `app.panes.opacity` and `app.vignette`: the bar always shows here, as every panel test before
    /// `app.panes.bar` was read had it
    pub look_config: LookConfig,
    /// your `app.mac.updates`
    pub mac_updates: bool,
    /// your `app.keys.*` (`set_config` changes them)
    pub your_keys: std::collections::HashMap<String, Vec<String>>,
    /// EXT-190: your extensions' own settings (`app.ext.<id>.<key>`), as set here
    pub ext_config: std::collections::BTreeMap<String, Value>,
    /// this Mac's name as core says it (GetConfig's `device`), whose layer `app.mac.updates` goes on; None: not said
    pub config_device: Option<String>,
    /// a test's: the first load never comes, as a live board's offline or signed out (links from outside wait: VEL-95)
    pub never_loads: bool,
    /// a test's (VEL-170): core hasn't said who you are, as a live board's whose first load failed (`me` and `me_id`
    /// empty) until a load gets through
    pub me_unknown: bool,
    /// a test's (VEL-181): the member signed in, in place of mem_2 (`sign_in_as`)
    signed_in_as: Option<String>,
    /// MB-944: posts whose ask closes as your answer goes (`closes_before_answer`), and the answers core turned down,
    /// by post, as the card says them
    closing: Vec<String>,
    answers_refused: std::collections::HashMap<String, String>,
    /// a test's: side threads show their first post alone until `sides_come`, as a live board's do while it loads them
    /// (it asks as one opens: VEL-95); where a reply is (`post_in_thread`) is known meanwhile, as GetPost says it
    pub sides_later: bool,
    /// a test's: these threads aren't in their channel's list, and its threads are loading, until `threads_come`, as a live
    /// board's channel whose threads haven't been asked for or answered yet (VEL-142)
    pub threads_later: Vec<String>,
    /// a test's (VEL-164): these tasks (refs) aren't in their project's list until core is asked for one (`want_task`),
    /// as a live board's task made since its project's list was read
    pub tasks_later: Vec<String>,
    /// every task `want_task` asked core for, in order (twice when asked twice)
    pub tasks_asked: std::cell::RefCell<Vec<String>>,
    /// a test's (VEL-164): this many of the first asks fail (offline, a timeout), as a live board's GetTask can; the
    /// task stays out of its list until it's asked again
    pub tasks_failing: usize,
    /// threads core's next answer no longer has in the Inbox (`leave_inbox`)
    inbox_left: Vec<String>,
    /// threads read here that were in the Inbox: core's ListInbox keeps a read item, read, so they stay in it (VEL-197)
    inbox_read: Vec<String>,
    /// what's been done in panes (`pane_input`), in order: (the pane, the input), as the live board would send them
    pub pane_inputs: Vec<(String, PaneInput)>,
    /// how long the fixture's extensions take to answer an input
    pub pane_delay: std::time::Duration,
    /// VEL-103: the forms its extensions ask for besides its nodes' (ext_forms.rs's fixture: rota's and grok's)
    pub extension_forms: Vec<ext_forms::ExtensionForm>,
    /// VEL-103: each layout the app saved to core (`save_layout`), in order
    pub layout_saves: Vec<Value>,
    /// set: they refuse every input sent from now on, saying this
    pub pane_refuse: Option<String>,
    /// the panes `open_pane` was asked for, in order (VEL-89): each is listed after the fixture's own, open, until
    /// `open_refuse` is set, when each ask is refused with it
    pub panes_asked: Vec<serde_json::Map<String, Value>>,
    pub open_refuse: Option<String>,
    /// how many times `open_pane` was called, refused or not
    pub open_tries: usize,
    /// threads whose posts are still coming, as a live board's are while core answers (`posts_loading`, VEL-64)
    pub posts_coming: Vec<String>,
    /// what the app last said is in view (`load_first`), the first first
    pub in_view: std::cell::RefCell<Vec<String>>,
    /// a rendition's sha256 -> why its bytes don't come (`media_problem`): set, `media` gives none for it
    pub media_problems: std::collections::HashMap<String, String>,
    /// a rendition's sha256 -> its bytes on this Mac so far, a fetch under way (`media_progress`): set, `media` gives
    /// none for it
    pub media_coming: std::collections::HashMap<String, u64>,
    /// a rendition's sha256, held behind other fetches under way: `media` gives none for it, `media_now` its bytes
    pub media_held: std::collections::HashSet<String>,
    /// set: they never answer inputs sent from now on, so each lapses after `pane_delay`
    pub pane_lapse: bool,
    /// each input's ticket is its place here + 1: when it went, and what it'll get
    pane_sent: Vec<(std::time::Instant, PaneAnswer)>,
    /// the tickets whose answer has been given (`pane_answer` said other than Waiting): they wait no more, whatever
    /// `pane_delay` is set to after
    pane_given: std::cell::RefCell<std::collections::HashSet<u64>>,
    /// your pins, the newest first (fixtures/pins.json); None: not read yet
    pub pins: Option<Vec<Pin>>,
    /// Today and your todos' days not read yet (`FixtureMode::Loading`)
    pub today_unread: bool,
    /// Machines' status, runs, parts, permission rules and new agents (machines.rs)
    pub machines: machines::MachinesFixture,
    /// grants on machines, as `pane.controlled` would bring them (controlled.rs); none unless a test or
    /// POINTMAN_NEXT_CONTROLLED puts one here
    pub controlled: controlled::Controlled,
    /// dd-panes (VEL-103): the screen pane (listed only with POINTMAN_NEXT_SCREEN_PANE, or when a test shows it) and
    /// its control from here (pane_control.rs)
    pub screen: pane_control::FixtureScreen,
    /// a thread's status lines as a test sets them (`set_status`), over the fixture's own
    status_lines: std::collections::HashMap<String, Vec<StatusLine>>,
    /// VEL-145: who's in a thread and the runs going on in it, as a test sets them (`set_present`, `set_runs`)
    presence: std::collections::HashMap<String, Vec<pb::Presence>>,
    thread_runs: std::collections::HashMap<String, Vec<pb::Run>>,
    /// goes up with each change a test makes as the stream would bring it (`set_status`, `arrive`, `edit`): `version()`
    changes: u64,
    /// side threads' replies, by (thread, root post), oldest first: never in the main stream (core's side threads)
    sides: Vec<(String, String, Vec<Post>)>,
    /// posts core answers GetPost for with not found (`post_gone`): a link may name one (`add_jump_threads`)
    gone: std::collections::HashSet<String>,
    /// your follows, and what writes have asked of core (writes.rs)
    pub writes: writes::WritesFixture,
    /// dd-tasks (VEL-104): Needs-you posts cleared and runs stopped here (thread_writes.rs)
    pub lists: thread_writes::ListsFixture,
    /// dd-tasks (VEL-104): the sidebar's folds and channels deleted here (sidebar_groups.rs)
    pub sidebar: sidebar_groups::SidebarFixture,
    /// the threads and channels made here so far (create.rs): the next one's id
    next_made: u64,
    /// set: making a thread, a channel or a DM is refused from now on, saying this (create.rs)
    pub create_refuse: Option<String>,
    /// the workspace as GetWorkspace has it: its Traces kept for, and your role in it (a member unless a test makes
    /// you its owner)
    pub workspace: FixtureWorkspace,
    /// machines' keep-awake changes (awake.rs)
    pub awake: awake::AwakeFixture,
    /// workflows switched, tested and deleted here (workflow_writes.rs)
    pub wf: workflow_writes::WorkflowsFixture,
    /// everything added to the workspace (ListExtensions), MCP servers' saves and removals applied (mcp_writes.rs)
    pub extensions: Vec<Extension>,
    /// lists' loads as a test sets them, keyed `channels`, `today`, `projects`, `search`, `terminals`, `workflows`; any other
    /// is Loaded
    pub loads: std::collections::HashMap<String, ListLoad>,
    /// no terminals listed (`with_terminals`: Open a terminal's stills with no rows)
    pub terminals_off: bool,
    /// the words searched for, in order (`search`)
    pub searched: Vec<String>,
    /// the calls (calls_fixture.rs): a live one with a busy agent, an ended one, and this device's once joined
    pub calls: calls_fixture::CallsFixture,
    /// dd-chips (VEL-102): the secrets' chips in posts (secrets.rs); a reveal shows `stand-in value of NAME` at once,
    /// unless `reveals_wait` (a test's: they stay Asking till it answers them itself)
    pub reveals: secrets::Reveals,
    pub reveals_wait: bool,
    /// VEL-130: the vault `secrets` gives (settings_fixture.rs: its four; `vault(40)` for `/secrets list`'s rows)
    pub vault: Vec<pb::Secret>,
    // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
    /// the approvals and what was done to them and to waiting devices (approvals.rs); none unless asked for
    /// (`with_approvals`, or POINTMAN_NEXT_APPROVALS=1 for stills), so other tests' counts stay as they are
    pub approvals: approvals::FixtureApprovals,
    /// VEL-105 step 2: Account's writes (account.rs)
    pub account: account::FixtureAccount,
    /// VEL-105 step 4: Agents' adds, removes and sign-ins (agents_writes.rs)
    pub agents: agents_writes::FixtureAgents,
    /// VEL-189: the marketplace (marketplace.rs)
    pub market: marketplace::FixtureMarket,
    // ---- end of step 1
    //
    // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
    /// the Security page's machine keys and writes (security.rs)
    pub security: security::FixtureSecurity,
    // ---- end of step 3
    //
    // ---- VEL-105 step 5b, dd-termapp
    /// what the app last handed the board for Settings › Terminals › Open terminals in ("" until it has)
    pub terminal_app_picked: String,
    // ---- end of step 5b
    // ---- VEL-105 step 6: Profiles (dd-notify): Older posts' pages (profiles.rs)
    pub profiles: profiles::FixtureProfiles,
    /// VEL-105 step 6b: the agents' settings and what the profile's writes did to them (agent_profiles.rs)
    pub agent_profiles: agent_profiles::FixtureAgentProfiles,
    //
    // ---- VEL-105 step 7, dd-machines: Machines' fixes and checks (health_fix.rs)
    pub fixes: health_fix::FixtureFixes,
    // ---- end of step 7
}

pub(crate) fn from<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("a fixture the API's types read")
}

const PLANNING: &str = include_str!("../fixtures/planning.json");
const UPDATES: &str = include_str!("../fixtures/updates.json");
const VEL_PROJECT: &str = include_str!("../fixtures/vel_project.json");

/// The states a board's columns are, with the category each belongs to (a kind's own names can differ).
pub const STATES: [(&str, &str); 6] = [
    ("Triage", "CATEGORY_TRIAGE"),
    ("Backlog", "CATEGORY_BACKLOG"),
    ("Todo", "CATEGORY_TODO"),
    ("In progress", "CATEGORY_ACTIVE"),
    ("In review", "CATEGORY_REVIEW"),
    ("Done", "CATEGORY_DONE"),
];

/// one of every block a post can hold (made up, in the API's own JSON)
const BLOCKS: &str = include_str!("../fixtures/blocks.json");

/// MB-1056: posts naming sign-ins in every state, for james (made up, in the API's own JSON)
const SIGN_INS: &str = include_str!("../fixtures/sign_ins.json");

/// The same posts, their sign-ins james-briggs's: what someone else's cards look like to you
fn sign_ins_for_another() -> String {
    SIGN_INS.replace(r#""person": {"id": "mem_2", "name": "james"}"#, r#""person": {"id": "mem_3", "name": "james-briggs"}"#)
        .replace("post_710", "post_711").replace("block_810", "block_811").replace("sgn_91", "sgn_92").replace("ch_30005", "ch_30006")
}

const COMMAND_CARDS: &str = include_str!("../fixtures/command_cards.json");

/// MB-1190: the same cards, run by james-briggs: what someone else's command looks like to you (no Cancel, no Try again)
fn command_cards_for_another() -> String {
    let mut v: serde_json::Value = serde_json::from_str(COMMAND_CARDS).expect("command_cards.json is JSON");
    for b in v["posts"].as_array_mut().into_iter().flatten().flat_map(|p| p["blocks"].as_array_mut().into_iter().flatten()) {
        if b.get("extensionAnswer").is_some() {
            b["extensionAnswer"]["askedBy"] = json!({"id": "mem_3", "name": "james-briggs"});
        }
    }
    v.to_string().replace("post_73", "post_74").replace("block_83", "block_93").replace("ch_30008", "ch_30009")
}

/// Their links still open: those not ended expire 15 minutes from now
fn sign_ins_now(text: &str) -> ListPostsResponse {
    let mut r = response_of(text);
    let soon = buffa_types::google::protobuf::Timestamp { seconds: unix_now() + 15 * 60, ..Default::default() };
    for s in r.linked.get_or_insert_default().sign_ins.iter_mut().filter(|s| s.state.to_i32() <= 2) {
        s.expires_at = soon.clone().into();
    }
    r
}

/// the pictures the two threads' image posts name, by file id
const IMAGES: &[(&str, &[u8])] = &[
    ("file_2610", include_bytes!("../fixtures/img/file_2610.png")),
    ("file_2618", include_bytes!("../fixtures/img/file_2618.png")),
    ("file_2626", include_bytes!("../fixtures/img/file_2626.png")),
    ("file_3711", include_bytes!("../fixtures/img/file_3711.png")),
    ("file_3723", include_bytes!("../fixtures/img/file_3723.png")),
    ("file_3753", include_bytes!("../fixtures/img/file_3753.png")),
    ("file_3766", include_bytes!("../fixtures/img/file_3766.png")),
    ("file_3820", include_bytes!("../fixtures/img/file_3820.png")),
    ("file_4012", include_bytes!("../fixtures/img/file_4012.png")),
];

fn response_of(text: &str) -> ListPostsResponse {
    serde_json::from_str(text).expect("a ListPosts response the API's types read")
}
/// GetTrace of the planning thread from 00:40 on 7 Nov: live, wave 3's helpers starting (554 spans)
const TRACE_PLANNING: &str = include_str!("../fixtures/trace_planning.json");
/// ListTraces for 7 days on 7 Nov (agents cut to a few per row)
const TRACES: &str = include_str!("../fixtures/traces.json");
/// GetTelemetry for 7 days by agent on 7 Nov (accounts renamed)
const TELEMETRY: &str = include_str!("../fixtures/telemetry.json");

fn posts_of(text: &str) -> Vec<Post> {
    serde_json::from_str::<ListPostsResponse>(text).expect("posts the API's types read").posts
}

impl FixtureBoard {
    /// MB-1056: two channels more, of posts naming sign-ins in every state: yours (Finance) and someone else's
    /// (Finance for James B). Not in the fixture unless asked for (POINTMAN_NEXT_SIGN_INS=1 for stills), so other
    /// tests' counts stay as they are.
    pub fn with_sign_ins(mut self) -> FixtureBoard {
        for (id, name, text) in [("ch_30005", "Finance", SIGN_INS.to_string()), ("ch_30006", "Finance for James B", sign_ins_for_another())] {
            let got = sign_ins_now(&text);
            self.channels.push(from(json!({"id": id, "kind": "KIND_CHANNEL", "name": name, "group": {"id": "grp_5"}, "joined": true,
                "createdBy": {"id": "mem_2", "name": "james"}, "postCount": got.posts.len(), "lastPostAt": "2026-12-03T02:25:00Z"})));
            if let Some(g) = self.groups.iter_mut().find(|g| g.id == "grp_5") {
                g.channels.push(from(json!({"id": id})));
            }
            self.posts.push((id.to_string(), std::sync::Arc::new(got.posts.clone())));
            self.context.push((id.to_string(), got));
        }
        self
    }

    /// MB-1190: two channels more, "Commands" (ch_30008: james's) and "Commands for James B" (ch_30009: the same, run by
    /// james-briggs), a command's card in each state: a form open, finishing, signed in, a key added, failed, cancelled,
    /// expired, then an ordinary verb running, done and failed. Not in the fixture unless asked for
    /// (POINTMAN_NEXT_COMMAND_CARDS=1 for stills), so other tests' counts stay as they are.
    pub fn with_command_cards(mut self) -> FixtureBoard {
        for (id, name, text) in [("ch_30008", "Commands", COMMAND_CARDS.to_string()), ("ch_30009", "Commands for James B", command_cards_for_another())] {
            let got = response_of(&text);
            self.channels.push(from(json!({"id": id, "kind": "KIND_CHANNEL", "name": name, "group": {"id": "grp_5"}, "joined": true,
                "createdBy": {"id": "mem_2", "name": "james"}, "postCount": got.posts.len(), "lastPostAt": "2026-12-22T06:20:00Z"})));
            if let Some(g) = self.groups.iter_mut().find(|g| g.id == "grp_5") {
                g.channels.push(from(json!({"id": id})));
            }
            self.posts.push((id.to_string(), std::sync::Arc::new(got.posts.clone())));
            self.context.push((id.to_string(), got));
        }
        self
    }

    /// MB-1153: a channel more, "spacesheep-gtm" (ch_30007): james's ask, then gtm's `n` spawns a minute apart, each
    /// agent in another live state (Spawn.live, MB-1152) and with a few replies, so they draw as one roster. Not in the
    /// fixture unless asked for (POINTMAN_NEXT_SPAWNS=6 or 24 for stills), so other tests' counts stay as they are.
    pub fn with_spawns(mut self, n: usize) -> FixtureBoard {
        const NAMES: [&str; 24] = [
            "content", "listings", "events", "market", "funnel", "comply", "seo", "ads", "social", "email", "press", "partners",
            "pricing", "docs", "launch", "onboard", "retain", "refer", "teams", "edu", "regions", "video", "survey", "community",
        ];
        const LIVE: [&str; 6] = ["LIVE_WORKING", "LIVE_NEEDS_YOU", "LIVE_ONLINE", "LIVE_IDLE", "LIVE_WORKING", "LIVE_OFFLINE"];
        let id = "ch_30007";
        let mut posts = vec![json!({"id": "post_72000", "channel": {"id": id}, "author": {"id": "mem_2", "name": "james"},
            "createdAt": "2026-12-21T01:59:00Z", "blocks": [{"id": "block_82000", "text": {"markdown":
            "@gtm lets work on gathering our GTM planning for the next quarter please. First the current efforts: content, listings and events."}}]})];
        let mut activity = vec![];
        for (i, name) in NAMES.iter().take(n).enumerate() {
            let post = format!("post_{}", 72001 + i);
            // the last one despawned, the rest ready with their live state; with more than 6, the first three are the
            // looks the 6 don't show first (Idle, Offline, Despawned), so a folded roster's still has them
            let gone = if n > 6 { i == 2 } else { i + 1 == n && n > 1 };
            let live = if n > 6 { LIVE[(i + 3) % LIVE.len()] } else { LIVE[i % LIVE.len()] };
            let live = if n > 6 && i == 1 { "LIVE_OFFLINE" } else { live };
            let mut spawn = json!({"agent": {"id": format!("mem_{}", 23000 + i), "name": format!("gtm{name}")}, "harness": "claude",
                "label": "Claude Code", "machine": {"id": "machine_1", "name": "mac-m4"}, "folder": "~/agents/sgtm-198",
                "state": if gone { "STATE_DESPAWNED" } else { "STATE_READY" },
                "task": format!("Own the {name} plan for Q1: what we do now, what's missing, and three moves with owners and dates.")});
            if !gone {
                spawn["live"] = json!(live);
            }
            posts.push(json!({"id": post, "channel": {"id": id}, "author": {"id": "mem_22300", "name": "gtm"},
                "createdAt": format!("2026-12-21T02:{:02}:00Z", 1 + i / 4), "blocks": [{"id": format!("block_{}", 82001 + i), "spawn": spawn}]}));
            let replies = [4, 5, 0, 7, 1, 0][i % 6];
            if replies > 0 {
                activity.push(json!({"post": {"id": post}, "thread": {"post": {"id": post}, "replies": replies}}));
            }
        }
        let got: ListPostsResponse = from(json!({"posts": posts, "activity": activity}));
        self.channels.push(from(json!({"id": id, "kind": "KIND_CHANNEL", "name": "spacesheep-gtm", "group": {"id": "grp_5"}, "joined": true,
            "createdBy": {"id": "mem_2", "name": "james"}, "postCount": got.posts.len(), "lastPostAt": "2026-12-21T02:06:00Z"})));
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == "grp_5") {
            g.channels.push(from(json!({"id": id})));
        }
        self.posts.push((id.to_string(), std::sync::Arc::new(got.posts.clone())));
        self.context.push((id.to_string(), got));
        self
    }

    /// EXT-231: a channel more, "spacesheep-pages" (ch_30008): Spacesheep's one post for a page's messages, a List of
    /// `n` rows (newest first) with `limit: 3, page: 10`, drawn as a spawn roster is: 3 rows, then pages of 10. Not in
    /// the fixture unless asked for (POINTMAN_NEXT_PAGE_MESSAGES=24 for stills), so other tests' counts stay as they are.
    pub fn with_page_messages(mut self, n: usize) -> FixtureBoard {
        const WORDS: [&str; 6] = [
            "Can the pricing table show yearly next to monthly?",
            "The chart on slide 3 has last quarter's numbers",
            "Make the hero shorter: two lines at most",
            "Typo in the second paragraph: \"recieve\"",
            "Add the launch date under the title",
            "Link the FAQ from the footer, please",
        ];
        const WHO: [&str; 3] = ["gtmcontent", "gtmlistings", "gtmevents"];
        let id = "ch_30008";
        let items: Vec<Value> = (0..n)
            .map(|i| {
                // newest first: row 1 is the last message
                let k = n - 1 - i;
                json!({"id": format!("msg_{}", 500 + k), "who": {"id": format!("mem_{}", 23000 + k % 3), "name": WHO[k % 3]},
                    "title": format!("{} ({})", WORDS[k % WORDS.len()], k + 1),
                    "subtitle": if k % 2 == 0 { "Session tab" } else { "Comment on the page" },
                    "at": format!("2026-12-22T04:{:02}:00Z", k % 60),
                    "link": format!("pointman://channel/{id}?post=post_{}", 73001 + k)})
            })
            .collect();
        let posts = vec![json!({"id": "post_73000", "channel": {"id": id}, "author": {"id": "mem_22500", "name": "spacesheep"},
            "createdAt": "2026-12-22T04:00:00Z", "blocks": [
                {"id": "block_83000", "text": {"markdown": format!("Messages from GTM plan: {n}")}},
                {"id": "block_83001", "list": {"style": "STYLE_ROWS", "limit": 3, "page": 10, "items": items}}]})];
        let got: ListPostsResponse = from(json!({"posts": posts}));
        self.channels.push(from(json!({"id": id, "kind": "KIND_CHANNEL", "name": "spacesheep-pages", "group": {"id": "grp_5"}, "joined": true,
            "createdBy": {"id": "mem_2", "name": "james"}, "postCount": got.posts.len(), "lastPostAt": "2026-12-22T04:00:00Z"})));
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == "grp_5") {
            g.channels.push(from(json!({"id": id})));
        }
        self.posts.push((id.to_string(), std::sync::Arc::new(got.posts.clone())));
        self.context.push((id.to_string(), got));
        self
    }

    /// The fixture as `mode` has it (POINTMAN_NEXT_FIXTURE, read by `fixture()`): its data only.
    pub fn with_mode(mut self, mode: FixtureMode) -> FixtureBoard {
        match mode {
            FixtureMode::Full => {}
            FixtureMode::Empty => {
                self.pins = Some(vec![]);
                self.channels.clear();
                for g in &mut self.groups {
                    g.channels.clear();
                }
                self.today.clear();
                self.projects.clear();
                self.tasks.clear();
                self.epics.clear();
                self.sprints.clear();
            }
            FixtureMode::Loading => {
                self.pins = None;
                // the channels not sent yet
                self.channels.clear();
                self.groups.clear();
                self.today_unread = true;
                // what a live board says meanwhile (ListLoad): Today, the projects and your channels still coming
                self.loads.insert("today".into(), ListLoad::Loading);
                self.loads.insert("projects".into(), ListLoad::Loading);
                self.loads.insert("channels".into(), ListLoad::Loading);
                self.machines.status = None;
                self.machines.health = None;
            }
        }
        self
    }

    /// Open a terminal as `look` has it (POINTMAN_NEXT_TERMINALS, read by `fixture()`): Shells, no terminals; Loading,
    /// None and Failed, no terminals and no nodes, so the panel says why it has no rows.
    pub fn with_terminals(mut self, look: TerminalsLook) -> FixtureBoard {
        let load = match look {
            TerminalsLook::Listed => return self,
            TerminalsLook::Shells => {
                self.terminals_off = true;
                return self;
            }
            TerminalsLook::Loading => ListLoad::Loading,
            TerminalsLook::None => ListLoad::Loaded,
            TerminalsLook::Failed => ListLoad::Failed { why: "the board answered 503".into(), offline: false },
        };
        self.terminals_off = true;
        self.awake.nodes = Some(vec![]);
        self.loads.insert("terminals".into(), load);
        self
    }

    pub fn new() -> FixtureBoard {
        let projects: Vec<Project> = [("project_1", "VEL", "Velocity"), ("project_2", "MB", "Message Board"),
            ("project_3", "AGC", "Agent clients"), ("project_4", "GTM", "Go to market")]
            .iter()
            .map(|(id, key, title)| from(json!({"id": id, "key": key, "work": {"title": title,
                "state": {"kind": "project", "name": "Active", "category": "CATEGORY_ACTIVE"}},
                "lead": {"name": "velocity"}, "goal": format!("{title}, as the board keeps it."),
                "progress": {"done": 2, "review": 1, "active": 3, "todo": 2, "backlog": 2}})))
            .collect();
        let vel: Value = serde_json::from_str(VEL_PROJECT).expect("the VEL fixture is JSON");
        let list = |k: &str| vel[k].as_array().cloned().unwrap_or_default();
        let mut tasks: Vec<Task> = list("tasks").into_iter().map(from).collect();
        for (i, project) in ["MB", "AGC", "GTM"].iter().enumerate() {
            for (j, (title, state)) in [("Fix the flaky test", "In progress"), ("Write the notes", "Todo"), ("Ship it", "Backlog")]
                .iter()
                .enumerate()
            {
                let cat = STATES.iter().find(|(n, _)| n == state).map(|s| s.1).unwrap_or_default();
                tasks.push(from(json!({"id": format!("task_{}", 1900 + i * 10 + j), "ref": format!("{project}-{}", 10 + j),
                    "project": {"id": format!("project_{}", i + 2), "name": project}, "rank": format!("{j:04}"),
                    "work": {"title": title, "kind": "task", "state": {"kind": "task", "name": state, "category": cat},
                             "createdAt": "2026-11-01T09:00:00Z", "revision": 1}})));
            }
        }
        let epics: Vec<Epic> = list("epics").into_iter().map(from).collect();
        let sprints: Vec<Sprint> = list("sprints").into_iter().map(from).collect();

        let members: Vec<Member> = [
            ("mem_2", "KIND_PERSON", "james", "James", false),
            ("mem_3", "KIND_PERSON", "james-briggs", "James Briggs", false),
            ("mem_20805", "KIND_AGENT", "velocity", "Velocity", true),
            ("mem_21026", "KIND_AGENT", "vel29-reply", "Vel29 Reply", true),
            ("mem_21020", "KIND_AGENT", "vel29-posts", "Vel29 Posts", true),
            ("mem_21", "KIND_AGENT", "vel23", "Vel23", false),
            ("mem_22", "KIND_AGENT", "airlane", "Airlane", true),
            ("mem_23", "KIND_AGENT", "agentgone", "Agentgone", false),
            ("mem_24", "KIND_ROBOT", "spacesheep", "Spacesheep", false),
            ("mem_25", "KIND_ROBOT", "board", "Board", false),
        ]
        .iter()
        .map(|(id, kind, handle, name, online)| from(json!({"id": id, "kind": kind, "handle": handle, "name": name, "online": online})))
        .collect();

        let mut channels: Vec<Channel> = vec![];
        let mut grouped: Vec<(String, String)> = vec![];
        let mut posts: Vec<(String, std::sync::Arc<Vec<Post>>)> = vec![];
        let mut add = |channel: &str, id: &str, title: &str, started_by: &str, unread: i32, mentions: i32, list: Vec<Post>| {
            let last = list.last().and_then(|p| p.created_at.as_option().map(|t| t.seconds)).unwrap_or(0);
            let mut c = json!({
                "id": id, "kind": "KIND_CHANNEL", "createdBy": {"id": "mem_2", "name": started_by}, "joined": true,
                "createdAt": "2026-10-31T04:16:54Z", "postCount": list.len(), "unread": unread, "mentions": mentions,
                "lastPostAt": iso(last), "lastPost": list.last().map(|p| json!({"id": p.id})),
            });
            match channel {
                "dm" => {
                    c["kind"] = json!("KIND_DM");
                    c["members"] = json!([{"id": if title == "airlane" { "mem_22" } else { "mem_3" }, "name": title}]);
                }
                "" => c["name"] = json!(title),
                g => {
                    c["name"] = json!(title);
                    c["group"] = json!({"id": g});
                }
            }
            channels.push(from(c));
            grouped.push((channel.to_string(), id.to_string()));
            posts.push((id.to_string(), std::sync::Arc::new(list)));
        };
        add("grp_2", "ch_28818", "Planning", "james", 2, 1, posts_of(PLANNING));
        add("grp_2", "ch_17421", "Updates", "velocity", 1, 0, posts_of(UPDATES));
        // dd-calls (VEL-109): its live call's card (calls_fixture.rs's LIVE_CALL), between its two posts so the thread's
        // first and last posts are as they were
        add("grp_2", "ch_30001", "VEL-29 shell: window and sidebar", "velocity", 0, 0, {
            let mut list = synth("velocity", &["Starting the GPUI shell.", "Sidebar and thread list first."]);
            list.insert(1, from(json!({"id": calls_fixture::LIVE_CARD, "author": {"id": "mem_3", "name": "james-briggs"},
                                        "createdAt": "2026-11-06T10:30:00Z", "call": {"id": calls_fixture::LIVE_CALL}})));
            list
        });
        add("grp_2", "ch_30002", "Spike results", "vel23", 0, 0, synth("vel23", &["Thread view in GPUI: 60 fps, IME works.", "Accessibility tree reads in agent-desktop."]));
        add("grp_3", "ch_31001", "Release 18", "airlane", 1, 0, synth("airlane", &["Release 18 is out.", "Notarised and live."]));
        add("grp_3", "ch_31002", "Node settings", "james", 0, 0, synth("james", &["Where do node settings live?"]));
        add("grp_3", "ch_31003", "Ideas", "james", 0, 0, synth("james", &["A second app beside today's."]));
        add("grp_1", "ch_32001", "Welcome", "james", 0, 0, synth("james", &["Welcome to the board."]));
        add("grp_1", "ch_32002", "Lunch", "james-briggs", 0, 0, synth("james-briggs", &["Anyone for lunch?"]));
        add("grp_5", "ch_30003", "Every block", "velocity", 0, 0, posts_of(BLOCKS));
        add("grp_5", "ch_33001", "Links", "james", 0, 0, synth("james", &["https://spacesheep.dev"]));
        add("", "ch_34001", "Release 17", "airlane", 0, 0, synth("airlane", &["Release 17."]));
        add("", "ch_34002", "Release 16", "airlane", 0, 0, synth("airlane", &["Release 16."]));
        add("dm", "ch_35001", "james-briggs", "james-briggs", 2, 1, synth("james-briggs", &["Can you look at the sidebar?", "Thanks."]));
        add("dm", "ch_36001", "airlane", "airlane", 0, 0, synth("airlane", &["Build is queued."]));
        let (files, more) = files::Fixture::new();
        for (thread, list) in more {
            if let Some(t) = channels.iter_mut().find(|t| t.id == thread) {
                t.post_count += list.len() as i32;
            }
            if let Some((_, ps)) = posts.iter_mut().find(|(t, _)| *t == thread) {
                std::sync::Arc::make_mut(ps).extend(list);
            }
        }
        let groups: Vec<Group> = [("grp_2", "pm-velocity"), ("grp_3", "pm-pointman"), ("grp_1", "general"), ("grp_5", "random")]
            .iter()
            .map(|(id, name)| from(json!({"id": id, "name": name,
                "channels": grouped.iter().filter(|(g, _)| g == id).map(|(_, c)| json!({"id": c})).collect::<Vec<_>>()})))
            .collect();
        let context = vec![("ch_28818".to_string(), response_of(PLANNING)), ("ch_17421".to_string(), response_of(UPDATES)),
            ("ch_30003".to_string(), response_of(BLOCKS))];
        FixtureBoard { channels, groups, projects, posts, tasks, epics, sprints, context, next_post: 99_000, layout: None, made: unix_now(), files, members, uploads: vec![], runs: vec![], cancelled: vec![], refuse_command: None, links_open: LinksOpen::Pane, today_sections: today_from_config(None), sidebar_items: FIXTURE_SIDEBAR.iter().map(|s| s.to_string()).collect(), today: Default::default(), shares_panes: Some(false), media_folders: None, terminal_config: TerminalConfig::default(), look_config: LookConfig { bar: PaneBar::Always, ..Default::default() }, mac_updates: true, your_keys: Default::default(), ext_config: Default::default(), config_device: Some("mac-m4".into()), never_loads: false, me_unknown: false, signed_in_as: None, closing: vec![], answers_refused: Default::default(), sides_later: false, threads_later: vec![], tasks_later: vec![], tasks_asked: Default::default(), tasks_failing: 0, inbox_left: vec![], inbox_read: vec![],
            pane_inputs: vec![], pane_delay: std::time::Duration::from_millis(700), extension_forms: ext_forms::fixture(), layout_saves: vec![], pane_refuse: None, posts_coming: vec![], in_view: Default::default(), media_problems: Default::default(), media_coming: Default::default(), media_held: Default::default(), pane_lapse: false, pane_sent: vec![], pane_given: Default::default(), pins: Some(pins::fixture()),
            // VEL-89's, on a line of their own
            panes_asked: vec![], open_refuse: None, open_tries: 0,
            // VEL-104's, on a line of their own
            lists: Default::default(), sidebar: Default::default(),
            // VEL-160's
            needs: None,
            machines: Default::default(), controlled: controlled_from_env(), screen: pane_control::FixtureScreen::from_env(), today_unread: false, status_lines: Default::default(), presence: Default::default(), thread_runs: Default::default(), changes: 0, gone: Default::default(), sides: vec![], writes: Default::default(), next_made: 0, create_refuse: None, workspace: Default::default(), awake: Default::default(), extensions: settings_fixture::extensions(), wf: Default::default(), loads: Default::default(), terminals_off: false, searched: vec![],
            // dd-chips (VEL-102)'s, on a line of their own
            reveals: Default::default(), reveals_wait: false, calls: Default::default(), vault: settings_fixture::secrets(),
            // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
            approvals: approvals_from_env(),
            account: Default::default(),
            agents: Default::default(),
            market: Default::default(),
            // ---- end of step 1
            //
            // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
            security: Default::default(),
            // ---- end of step 3
            terminal_app_picked: String::new(),
            // ---- VEL-105 step 6: Profiles (dd-notify)
            profiles: Default::default(),
            agent_profiles: Default::default(),
            //
            // ---- VEL-105 step 7, dd-machines
            fixes: Default::default(),
            // ---- end of step 7
            }
            // dd-tasks: VEL-37's comments (tasks.rs)
            .with_task_comments()
    }

    /// A list's load as a test set it (`loads`), else Loaded.
    fn load(&self, key: &str) -> ListLoad {
        self.loads.get(key).cloned().unwrap_or(ListLoad::Loaded)
    }

    /// The inputs answered as taken so far, applied to the panes' content as an extension would: a row ticked, added,
    /// changed, moved or deleted; a form's values kept as its fields' values; a board's card moved, ranked, edited or
    /// made. (A tap, a select, an open, a comment and the rest change nothing the fixture shows.)
    fn apply_taken(&self, panes: &mut [Value]) {
        for (i, (pane, input)) in self.pane_inputs.iter().enumerate() {
            if self.pane_answer(i as u64 + 1) != Some(PaneAnswer::Taken) {
                continue;
            }
            if let Some(board) = panes.iter_mut().find(|p| p["id"] == json!(pane)).and_then(|p| p.pointer_mut("/snapshot/board")) {
                apply_board(board, input, i);
            }
            let Some(blocks) = panes.iter_mut().find(|p| p["id"] == json!(pane)).map(|p| &mut p["snapshot"]["blocks"]) else {
                continue;
            };
            let Some(path) = blocks.as_array().and_then(|b| block_path(b, input.block())) else { continue };
            let Some(block) = blocks.pointer_mut(&path) else { continue };
            match input {
                PaneInput::Check { item, done, .. } => {
                    for it in block["input"]["checklist"]["items"].as_array_mut().into_iter().flatten() {
                        if it["id"] == json!(item) {
                            it["done"] = json!(done);
                        }
                    }
                }
                PaneInput::Submit { values, .. } => {
                    for f in block["input"]["form"]["fields"].as_array_mut().into_iter().flatten() {
                        if let Some(v) = f["id"].as_str().and_then(|id| values.get(id)) {
                            f["value"] = pane_input::value_text(v).map(Value::String).unwrap_or(Value::Null);
                        }
                    }
                }
                PaneInput::Add { text, after, .. } => {
                    if let Some(items) = block["input"]["checklist"]["items"].as_array_mut() {
                        let row = json!({"id": format!("added-{}", i + 1), "text": text, "done": false});
                        let at = after.as_ref().and_then(|a| items.iter().position(|it| it["id"] == json!(a))).map_or(items.len(), |p| p + 1);
                        items.insert(at, row);
                    }
                }
                PaneInput::EditText { item, text, .. } => {
                    for it in block["input"]["checklist"]["items"].as_array_mut().into_iter().flatten() {
                        if it["id"] == json!(item) {
                            it["text"] = json!(text);
                        }
                    }
                }
                PaneInput::Delete { item, .. } => {
                    if let Some(items) = block["input"]["checklist"]["items"].as_array_mut() {
                        items.retain(|it| it["id"] != json!(item));
                    }
                }
                PaneInput::Reorder { item, before, after, .. } => {
                    if let Some(items) = block["input"]["checklist"]["items"].as_array_mut() {
                        move_row(items, item, before.as_deref(), after.as_deref());
                    }
                }
                _ => {}
            }
        }
    }
}

/// A board's input taken (the fixture's), on its items: a card to another state (and that state's category, as an
/// extension's tracker.toml maps it), before or after another, its fields changed, or a new one (`created-<n>`, n the
/// input's number).
fn apply_board(board: &mut Value, input: &PaneInput, i: usize) {
    let category = match input {
        PaneInput::Move { to, .. } => board["states"].as_array().into_iter().flatten().find(|s| s["name"] == json!(to)).map(|s| s["category"].clone()),
        _ => None,
    };
    let Some(items) = board.get_mut("items").and_then(Value::as_array_mut) else { return };
    match input {
        PaneInput::Move { item, to } => {
            for it in items.iter_mut().filter(|it| it["id"] == json!(item)) {
                it["state"] = json!(to);
                if let Some(c) = &category {
                    it["category"] = c.clone();
                }
            }
        }
        PaneInput::Rank { item, before, after } => move_row(items, item, before.as_deref(), after.as_deref()),
        PaneInput::Edit { item, fields } => {
            for it in items.iter_mut().filter(|it| it["id"] == json!(item)) {
                for (k, v) in fields {
                    it[k.as_str()] = v.clone();
                }
            }
        }
        PaneInput::Create { fields } => {
            let mut card = json!({"id": format!("created-{}", i + 1)});
            for (k, v) in fields {
                card[k.as_str()] = v.clone();
            }
            items.push(card);
        }
        _ => {}
    }
}

/// `item` moved just before `before`, else just after `after` (a list's rows, a board's cards, by id).
fn move_row(items: &mut Vec<Value>, item: &str, before: Option<&str>, after: Option<&str>) {
    let Some(from) = items.iter().position(|it| it["id"] == json!(item)) else { return };
    let moving = items.remove(from);
    let at = match (before, after) {
        (Some(b), _) => items.iter().position(|it| it["id"] == json!(b)),
        (None, Some(a)) => items.iter().position(|it| it["id"] == json!(a)).map(|p| p + 1),
        (None, None) => None,
    };
    items.insert(at.unwrap_or(from).min(items.len()), moving);
}

/// Where a block is by its name, among blocks and inside their stacks and tabs (the fixture's JSON), as a JSON
/// pointer from the blocks array: "/3/layout/stack/children/1".
fn block_path(blocks: &[Value], name: &str) -> Option<String> {
    for (i, b) in blocks.iter().enumerate() {
        if b["name"] == json!(name) {
            return Some(format!("/{i}"));
        }
        if let Some(c) = b.pointer("/layout/stack/children").and_then(Value::as_array) {
            if let Some(p) = block_path(c, name) {
                return Some(format!("/{i}/layout/stack/children{p}"));
            }
        }
        for (t, tab) in b.pointer("/layout/tabs/tabs").and_then(Value::as_array).into_iter().flatten().enumerate() {
            if let Some(p) = tab["children"].as_array().and_then(|c| block_path(c, name)) {
                return Some(format!("/{i}/layout/tabs/tabs/{t}/children{p}"));
            }
        }
    }
    None
}

/// the biggest file the fixture takes, as core's upload limit would refuse one
pub const FIXTURE_MOST: usize = 100 << 20;

impl FixtureBoard {
    /// A Waiting on you card's post as the card says it (its id, its author, its first line, where it is, and when),
    /// picked as core's today.py picks it, from what's waiting: the thread's newest open decision, in its main stream
    /// or a side thread, else its newest post. VEL-160: it was always the newest main-stream post, so a card for a
    /// decision in a side thread showed "Thanks." and its link missed the decision.
    fn last_post(&self, thread: &str) -> Option<today::CardPost> {
        let (_, posts) = self.posts.iter().find(|(t, _)| t == thread)?;
        let sides = self.sides.iter().filter(|(t, _, _)| t == thread).flat_map(|(_, _, replies)| replies.iter());
        let open = |p: &&Post| posts::open_decision(p).is_some();
        let at = |p: &&Post| p.created_at.as_option().map(|t| (t.seconds, t.nanos)).unwrap_or_default();
        let p = posts.iter().chain(sides).filter(open).max_by_key(at).or(posts.last())?;
        let text = serde_json::to_value(p).ok().and_then(|v| v["blocks"].as_array().and_then(|b| b.iter().find_map(|b| b["text"]["markdown"].as_str().map(str::to_string)))).unwrap_or_default();
        let author = serde_json::to_value(p).ok().and_then(|v| v["author"]["handle"].as_str().or(v["author"]["name"].as_str()).map(str::to_string)).unwrap_or_default();
        // where it is, as a card says it: its channel's name, or DM
        let channel = self.channels.iter().find(|t| t.id == thread).map(|t| t);
        let context = match channel {
            Some(c) if c.kind.as_known() == Some(pb::channel::Kind::KIND_DM) => "DM".to_string(),
            Some(c) => c.name.clone().unwrap_or_default(),
            None => String::new(),
        };
        let at = p.created_at.as_option().map(|t| iso(t.seconds));
        Some(today::CardPost { id: p.id.clone(), author, text: text.lines().next().unwrap_or_default().to_string(), context, at })
    }

    /// Bench fixture: makes `thread` hold `n` posts (its own, repeated with fresh ids), for the latency bench.
    pub fn inflate(&mut self, thread: &str, n: usize) {
        let Some((_, posts)) = self.posts.iter_mut().find(|(t, _)| t == thread) else { return };
        let base = posts.clone();
        if base.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut p = base[i % base.len()].clone();
            p.id = format!("post_b{i}");
            p.reply_to = Default::default();
            p.in_thread = Default::default();
            out.push(p);
        }
        *posts = std::sync::Arc::new(out);
    }

    /// VEL-170: core says who you are at last, as a live board's load that gets through does (`me` and `me_id` set, its
    /// version moved, so the window draws the posts again)
    pub fn learn_me(&mut self) {
        self.me_unknown = false;
        self.changes += 1;
    }

    /// VEL-181: `member` signs in, as a live board's is once core has said who the new token is.
    pub fn sign_in_as(&mut self, member: &str) {
        self.signed_in_as = Some(member.to_string());
        self.changes += 1;
    }

    /// A thread's status lines from now on, as core's thread.status would bring them (an empty list: none).
    /// Its members for these (none: core couldn't be read), the ones it had back (VEL-231)
    pub fn swap_members(&mut self, members: Vec<Member>) -> Vec<Member> {
        std::mem::replace(&mut self.members, members)
    }

    pub fn set_status(&mut self, thread: &str, lines: Vec<StatusLine>) {
        self.status_lines.insert(thread.to_string(), lines);
        self.changes += 1;
    }

    /// VEL-145: who's in a thread from now on, as thread.present would bring them
    pub fn set_present(&mut self, thread: &str, present: Vec<pb::Presence>) {
        self.presence.insert(thread.to_string(), present);
        self.changes += 1;
    }

    /// VEL-145: the runs going on in a thread from now on (each as run.updated would bring it: a finished one goes)
    pub fn set_runs(&mut self, thread: &str, runs: Vec<pb::Run>) {
        let now = at_work::merged(&[], &runs);
        self.thread_runs.insert(thread.to_string(), now);
        self.changes += 1;
    }

    /// Someone's post coming in at the end of its thread, as the stream would bring it.
    pub fn arrive(&mut self, post: Post) {
        let thread = post.channel.as_option().map(|t| t.id.clone()).unwrap_or_default();
        // a side thread's reply goes there, and in the main stream only when it's sent also in the thread
        if let Some(root) = post.in_thread.as_option().map(|r| r.id.clone()) {
            let also = post.also_in_channel;
            self.side_reply(&thread, &root, post.clone());
            self.changes += 1;
            if !also {
                return;
            }
        }
        if let Some((_, posts)) = self.posts.iter_mut().find(|(t, _)| *t == thread) {
            std::sync::Arc::make_mut(posts).push(post);
            self.changes += 1;
        }
    }

    /// MB-1190: a command's card changed in place, wherever it is (a channel's stream, a side thread, or both)
    fn put_card(&mut self, post: Post) {
        for (_, list) in self.posts.iter_mut() {
            if let Some(ix) = list.iter().position(|p| p.id == post.id) {
                std::sync::Arc::make_mut(list)[ix] = post.clone();
            }
        }
        for (_, _, list) in self.sides.iter_mut() {
            if let Some(ix) = list.iter().position(|p| p.id == post.id) {
                list[ix] = post.clone();
            }
        }
        self.changes += 1;
    }

    /// A side thread's reply, kept with its side thread (oldest first).
    fn side_reply(&mut self, thread: &str, root: &str, post: Post) {
        match self.sides.iter_mut().find(|(t, r, _)| t == thread && r == root) {
            Some((_, _, replies)) => replies.push(post),
            None => self.sides.push((thread.to_string(), root.to_string(), vec![post])),
        }
    }

    /// A side thread of `n` replies under `root` in `thread`, by `who` (a member's name), each reply's words
    /// `words(i)`: a scenario's side thread, as its stand-in core would have it.
    pub fn add_side(&mut self, thread: &str, root: &str, n: usize, who: &str, words: impl Fn(usize) -> String) {
        for i in 0..n {
            self.next_post += 1;
            let post: Post = from(json!({"id": format!("post_{}", self.next_post), "channel": {"id": thread},
                "author": {"id": format!("mem_{who}"), "name": who}, "createdAt": format!("2026-11-07T08:{:02}:00Z", i.min(59)),
                "inThread": {"id": root}, "blocks": [{"id": format!("block_{}", self.next_post), "text": {"markdown": words(i)}}]}));
            self.side_reply(thread, root, post);
        }
        self.changes += 1;
    }

    /// Whether `t` is waiting on you (Needs you): kept once a thread's read or a decision answered (VEL-160), else its
    /// mentions, as the fixture's made.
    fn waiting(&self, t: &Thread) -> bool {
        match &self.needs {
            Some(n) => n.contains(&t.id),
            None => t.mentions > 0,
        }
    }

    /// Core's next answer no longer has `thread` in the Inbox, read or not, as a live board's when it has left core's list.
    pub fn leave_inbox(&mut self, thread: &str) {
        self.inbox_left.push(thread.to_string());
        self.changes += 1;
    }

    /// Needs you's threads from now on: as they are, kept apart from the counts that reading zeroes (VEL-160).
    pub(crate) fn needs_kept(&mut self) -> &mut Vec<String> {
        if self.needs.is_none() {
            self.needs = Some(self.channels.iter().filter(|t| t.mentions > 0).map(|t| t.id.clone()).collect());
        }
        self.needs.get_or_insert_default()
    }

    /// A decision in `thread`'s main stream, its newest post: `who` asks you to pick one of `options` (the first their
    /// pick), with `words` saying why, as an agent's Ask block (VEL-160). Its post's id.
    pub fn add_ask(&mut self, thread: &str, who: &str, words: &str, options: &[&str]) -> String {
        self.next_post += 1;
        let id = format!("post_{}", self.next_post);
        let post: Post = from(json!({"id": id, "channel": {"id": thread}, "author": {"id": format!("mem_{who}"), "name": who},
            "createdAt": "2026-11-16T08:40:00Z", "blocks": [
                {"id": format!("block_{}", self.next_post), "text": {"markdown": words}},
                {"id": format!("block_{}_ask", self.next_post), "ask": {"state": "STATE_OPEN", "asker": {"id": format!("mem_{who}"), "name": who},
                    "decides": [{"id": "mem_2", "name": "james"}], "choice": {"options": options, "pick": 1}}}]}));
        self.arrive(post);
        id
    }

    /// VEL-181: `who`'s form in `thread`'s main stream, its newest post, as ask_secret's card comes: what the vault calls it,
    /// its plain title, why, and its values as core's SecretField says them (none: the item is one value). Its post's id.
    pub fn add_form(&mut self, thread: &str, who: &str, name: &str, title: &str, why: &str, fields: Value) -> String {
        self.next_post += 1;
        let id = format!("post_{}", self.next_post);
        let post: Post = from(json!({"id": id, "channel": {"id": thread}, "author": {"id": format!("mem_{who}"), "name": who},
            "createdAt": "2026-11-25T01:40:00Z", "blocks": [
                {"id": format!("block_{}_ask", self.next_post), "ask": {"state": "STATE_OPEN", "asker": {"id": format!("mem_{who}"), "name": who},
                    "decides": [{"id": "mem_2", "name": "james"}], "secret": {"name": name, "title": title, "why": why, "fields": fields}}}]}));
        self.arrive(post);
        id
    }

    /// MB-944: a session's permission prompt in `thread`'s main stream, its newest post, as a pane's question comes
    /// (loupe's Bash prompt: KIND_PERMISSION, its machine and pane, keyed options). Its post's id.
    pub fn add_permission_question(&mut self, thread: &str, who: &str, text: &str, options: &[&str]) -> String {
        self.next_post += 1;
        let id = format!("post_{}", self.next_post);
        let opts: Vec<Value> = options.iter().enumerate().map(|(i, o)| json!({"key": (i + 1).to_string(), "label": o})).collect();
        let post: Post = from(json!({"id": id, "channel": {"id": thread}, "author": {"id": format!("mem_{who}"), "name": who},
            "createdAt": "2026-11-18T06:45:03Z", "blocks": [
                {"id": format!("block_{}_ask", self.next_post), "ask": {"state": "STATE_OPEN", "asker": {"id": format!("mem_{who}"), "name": who},
                    "question": {"text": text, "options": opts, "id": format!("q_{}", self.next_post), "kind": "KIND_PERMISSION",
                        "machine": {"id": "machine_1", "name": "mac-m4"}, "pane": format!("{who}-pane")}}}]}));
        self.arrive(post);
        id
    }

    /// A permission card in `root`'s side thread in `thread` (VEL-177): `who` asks for `rule`, open, Approve and Not now
    /// on it. Its post's id.
    pub fn add_side_permission(&mut self, thread: &str, root: &str, who: &str, rule: &str) -> String {
        self.next_post += 1;
        let id = format!("post_{}", self.next_post);
        let post: Post = from(json!({"id": id, "channel": {"id": thread}, "author": {"id": format!("mem_{who}"), "name": who},
            "createdAt": "2026-11-24T01:30:00Z", "inThread": {"id": root}, "blocks": [
                {"id": format!("block_{}_ask", self.next_post), "ask": {"state": "STATE_OPEN", "asker": {"id": format!("mem_{who}"), "name": who},
                    "permission": {"id": format!("perm_{}", self.next_post), "rule": rule, "list": "permissions.allow",
                        "machine": {"id": "machine_1", "name": "mac-m4"}, "file": "~/.claude/settings.json", "why": "to build"}}}]}));
        self.side_reply(thread, root, post);
        self.changes += 1;
        id
    }

    /// A decision in `root`'s side thread in `thread`: `who` asks you to pick one of `options` (the first their pick),
    /// with `words` saying why, as an agent's Ask block (VEL-156). Its post's id.
    pub fn add_side_ask(&mut self, thread: &str, root: &str, who: &str, words: &str, options: &[&str]) -> String {
        self.next_post += 1;
        let id = format!("post_{}", self.next_post);
        let post: Post = from(json!({"id": id, "channel": {"id": thread}, "author": {"id": format!("mem_{who}"), "name": who},
            "createdAt": "2026-11-16T08:40:00Z", "inThread": {"id": root}, "blocks": [
                {"id": format!("block_{}", self.next_post), "text": {"markdown": words}},
                {"id": format!("block_{}_ask", self.next_post), "ask": {"state": "STATE_OPEN", "asker": {"id": format!("mem_{who}"), "name": who},
                    "decides": [{"id": "mem_2", "name": "james"}], "choice": {"options": options, "pick": 1}}}]}));
        self.side_reply(thread, root, post);
        self.changes += 1;
        id
    }

    /// The side threads' replies held back by `sides_later` come in, as a live board's load of them does.
    pub fn sides_come(&mut self) {
        self.sides_later = false;
        self.changes += 1;
    }

    /// The threads held back by `threads_later` come into their channels' lists, as a live board's ListThreads answers.
    pub fn threads_come(&mut self) {
        self.threads_later.clear();
        self.changes += 1;
    }

    /// A post edited in place (its words, its ask answered), as the stream would bring it: the post with its id.
    pub fn edit(&mut self, post: Post) {
        for (_, posts) in self.posts.iter_mut() {
            if let Some(ix) = posts.iter().position(|p| p.id == post.id) {
                std::sync::Arc::make_mut(posts)[ix] = post;
                self.changes += 1;
                return;
            }
        }
    }

    /// Two threads for jumps to posts, as the Mac app's keys-smoke has its own core for them (main.swift's
    /// jumpChecks), in #pm-pointman: "Jumps", thread 5000 of 300 posts (post_5000 its first, post_5299 its newest:
    /// longer than a page of ListPosts), and "Another thread", 6000 of 30. post_5401 is gone: GetPost says not found
    /// (`post_gone`).
    pub fn add_jump_threads(&mut self) {
        let at = |id: u64| 1_792_300_000 + (id % 1000) as i64 * 60;
        for (thread, title, n) in [(5000u64, "Jumps", 300u64), (6000, "Another thread", 30)] {
            let list: Vec<Post> = (thread..thread + n)
                .map(|id| {
                    let (who, name) = if id % 2 == 0 { ("mem_2", "james") } else { ("mem_20805", "velocity") };
                    from(json!({"id": format!("post_{id}"), "channel": {"id": format!("ch_{thread}")},
                                "author": {"id": who, "name": name}, "createdAt": iso(at(id)),
                                "blocks": [{"id": format!("block_{id}"), "text": {"markdown": format!("Post {id} of the long thread.")}}]}))
                })
                .collect();
            self.channels.push(from(json!({
                "id": format!("ch_{thread}"), "kind": "KIND_CHANNEL", "name": title, "createdBy": {"id": "mem_2", "name": "james"},
                "createdAt": iso(at(thread)), "postCount": n, "joined": true, "group": {"id": "grp_3"},
                "lastPostAt": iso(at(thread + n - 1)),
            })));
            if let Some(g) = self.groups.iter_mut().find(|g| g.id == "grp_3") {
                g.channels.push(pb::ChannelRef { id: format!("ch_{thread}"), ..Default::default() });
            }
            self.posts.push((format!("ch_{thread}"), std::sync::Arc::new(list)));
        }
        self.gone.insert("post_5401".into());
        self.changes += 1;
    }

    pub fn uploads(&self) -> &[(String, Attachment, Vec<u8>)] {
        &self.uploads
    }

    /// a project's key, from its id or key
    fn key_of(&self, project: &str) -> String {
        self.projects.iter().find(|p| p.id == project || p.key == project).map(|p| p.key.clone()).unwrap_or_else(|| project.to_string())
    }
}

impl Default for FixtureBoard {
    fn default() -> Self {
        Self::new()
    }
}

pub fn iso(secs: i64) -> String {
    // days since 1970-01-01 to a civil date (Howard Hinnant's algorithm), enough for a fixture's timestamps
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// POINTMAN_NEXT_APPROVALS=1: the fixture has its three approvals waiting (approvals.rs), to see Needs you's cards
/// without a board; none otherwise.
fn approvals_from_env() -> approvals::FixtureApprovals {
    match std::env::var("POINTMAN_NEXT_APPROVALS").as_deref() {
        Ok("1") => approvals::FixtureApprovals::new(unix_now()),
        _ => Default::default(),
    }
}

impl FixtureBoard {
    /// VEL-105: the fixture with its three approvals waiting, made now (approvals.rs).
    pub fn with_approvals(mut self) -> Self {
        self.approvals = approvals::FixtureApprovals::new(unix_now());
        self
    }
}

/// POINTMAN_NEXT_CONTROLLED=<machine>: the fixture has James controlling that machine's screen pane from his iPad for an
/// hour, as `pane.controlled` would say it (to see the banner without a board).
fn controlled_from_env() -> controlled::Controlled {
    let mut c = controlled::Controlled::default();
    if let Some(machine) = std::env::var("POINTMAN_NEXT_CONTROLLED").ok().filter(|m| !m.trim().is_empty()) {
        c.take(&controlled::fixture_grant(machine.trim(), "pane_31", unix_now() + 3600), unix_now());
    }
    c
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A made-up waterfall for a traces row the fixtures have no GetTrace of: its first agents, two runs each with an
/// idle gap between, model calls each with a tool call or a few, the odd error; the same every time for a row.
fn synth_trace(row: &pb::traces_view::Row) -> pb::WaterfallView {
    let mut seed: u64 = row.id.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let mut rnd = move |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n.max(1)
    };
    let tools = [("Bash", "shell"), ("Read", "files"), ("Edit", "files"), ("Grep", "files"), ("get_thread", "Pointman"),
        ("create_post", "Pointman"), ("WebFetch", "web")];
    let mut spans: Vec<Value> = vec![];
    let mut end_all = 0i64;
    for (a, agent) in row.agents.iter().take(3).enumerate() {
        let handle = agent.name.clone();
        let mut at = a as i64 * 20_000 + rnd(5_000) as i64;
        let a_start = at;
        let a_ix = spans.len();
        spans.push(json!({"id": format!("a:{handle}"), "kind": "KIND_AGENT", "name": format!("@{handle}"),
            "agent": {"id": agent.id, "name": handle}, "model": "claude-opus-5-5", "startMs": at, "state": "STATE_OK"}));
        for r in 0..2 {
            let run = format!("r:{}{}{}", row.id, a, r);
            let r_ix = spans.len();
            spans.push(json!({"id": run, "parent": format!("a:{handle}"), "kind": "KIND_RUN", "name": format!("Run {}{}{}", row.id, a, r),
                "detail": if r == 0 { format!("mention from @james in “{}”", row.title) } else { "side from @velocity".into() },
                "agent": {"id": agent.id, "name": handle}, "startMs": at, "state": "STATE_OK"}));
            let steps = 4 + rnd(5);
            for s in 0..steps {
                let took = 1_500 + rnd(7_000) as i64;
                let repeat = if rnd(4) == 0 { 3 } else { 1 };
                let (tool, service) = tools[if repeat > 1 { 0 } else { rnd(tools.len() as u64) as usize }];
                spans.push(json!({"id": format!("l:{run}.{s}"), "parent": run, "kind": "KIND_LLM", "name": "Model call",
                    "detail": tool, "agent": {"id": agent.id, "name": handle}, "model": "claude-opus-5-5",
                    "startMs": at, "endMs": at + took, "tokensIn": 800 + rnd(3_000), "tokensOut": 20 + rnd(400),
                    "tokensCached": 20_000 + rnd(40_000), "state": "STATE_OK"}));
                at += took;
                for k in 0..repeat {
                    let took = 150 + rnd(if tool == "WebFetch" { 9_000 } else { 2_500 }) as i64;
                    let error = rnd(9) == 0;
                    spans.push(json!({"id": format!("t:{run}.{s}.{k}"), "parent": run, "kind": "KIND_TOOL", "name": tool,
                        "service": service, "agent": {"id": agent.id, "name": handle}, "startMs": at, "endMs": at + took,
                        "state": if error { "STATE_ERROR" } else { "STATE_OK" }}));
                    at += took;
                }
            }
            let cost = (rnd(40) as f64 + 5.) / 100.;
            spans[r_ix]["endMs"] = json!(at);
            spans[r_ix]["costUsd"] = json!(cost);
            if r == 0 {
                at += 45_000 + rnd(60_000) as i64; // idle till the next run: a break on the axis
            }
        }
        spans[a_ix]["endMs"] = json!(at);
        spans[a_ix]["startMs"] = json!(a_start);
        end_all = end_all.max(at);
    }
    let start = row.start.as_option().map(|t| t.seconds).unwrap_or(0);
    let totals = row.totals.as_option().map(|t| json!({"ms": end_all, "costUsd": t.cost_usd, "tokens": t.tokens,
        "tokensCached": t.tokens_cached, "llmCalls": t.llm_calls, "toolCalls": t.tool_calls, "errors": t.errors}));
    from(json!({"title": row.title, "state": "STATE_DONE", "started": iso(start), "totals": totals,
        "channel": {"id": row.channel.as_option().map(|t| t.id.clone()).unwrap_or_default()}, "spans": spans}))
}

fn synth(author: &str, texts: &[&str]) -> Vec<Post> {
    texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            from(json!({"id": format!("post_{}", 50_000 + i), "author": {"id": "mem_9", "name": author},
                        "createdAt": format!("2026-11-06T1{}:00:00Z", i % 10),
                        "blocks": [{"id": format!("block_{}", 60_000 + i), "text": {"markdown": t}}]}))
        })
        .collect()
}

impl Board for FixtureBoard {
    fn me(&self) -> String {
        if self.me_unknown { String::new() } else { "james".into() }
    }

    fn me_id(&self) -> String {
        match &self.signed_in_as {
            Some(id) => id.clone(),
            None if self.me_unknown => String::new(),
            None => "mem_2".into(),
        }
    }

    fn counts(&self) -> Counts {
        let needs = self.needs_you().len() as u32;
        Counts { today_waiting: needs + 1, needs_you: needs, inbox_unread: self.inbox().iter().map(|t| t.unread.max(0) as u32).sum() }
    }

    fn projects(&self) -> Vec<Project> {
        self.projects.clone()
    }

    fn channels(&self) -> Vec<Channel> {
        let mut out: Vec<Channel> =
            self.channels.iter().filter(|t| t.joined && !self.threads_later.contains(&t.id) && !thread_writes::archived(t)).map(|t| t.clone()).collect();
        out.sort_by_key(|c| std::cmp::Reverse(c.last_post_at.as_option().map_or(0, |t| t.seconds)));
        out
    }

    fn channels_load(&self) -> ListLoad {
        if self.threads_later.is_empty() { self.load("channels") } else { ListLoad::Loading }
    }

    fn channel(&self, id: &str) -> Option<Channel> {
        self.channels.iter().find(|t| t.id == id && !self.threads_later.contains(&t.id)).cloned()
    }

    fn members(&self) -> Vec<Member> {
        self.members.clone()
    }

    fn groups(&self) -> Vec<Group> {
        self.groups.clone()
    }

    fn inbox(&self) -> Vec<Thread> {
        self.channels.iter().filter(|t| (t.unread > 0 || self.inbox_read.contains(&t.id)) && !self.inbox_left.contains(&t.id)).map(|t| t.clone()).collect()
    }

    fn needs_you(&self) -> Vec<Thread> {
        self.channels.iter().filter(|t| self.waiting(t)).map(|t| t.clone()).collect()
    }

    fn tasks(&self, project: &str) -> Vec<Task> {
        let key = self.key_of(project);
        let asked = self.tasks_asked.borrow();
        // core's answers: the asks after the ones that failed
        let here = |t: &Task| !self.tasks_later.contains(&t.r#ref) || asked.iter().skip(self.tasks_failing).any(|a| *a == t.r#ref);
        let mut tasks: Vec<Task> =
            self.tasks.iter().filter(|t| t.project.as_option().is_some_and(|p| p.name == key) && here(t)).cloned().collect();
        tasks.sort_by(|a, b| a.rank.cmp(&b.rank));
        tasks
    }

    /// Core answers at once (or fails, `tasks_failing`): a task held back (`tasks_later`) joins its list, and the
    /// board's version moves either way, as a live board's does when its loader has tried.
    fn want_task(&self, task: &str) {
        self.tasks_asked.borrow_mut().push(task.to_string());
    }

    fn epics(&self, project: &str) -> Vec<Epic> {
        let key = self.key_of(project);
        self.epics.iter().filter(|e| e.project.as_option().is_some_and(|p| p.name == key)).cloned().collect()
    }

    fn sprints(&self, project: &str) -> Vec<Sprint> {
        if self.key_of(project) == "VEL" { self.sprints.clone() } else { vec![] }
    }

    fn move_task(&mut self, task: &str, state: &str) -> Option<Task> {
        self.write_move(task, state, false)
    }

    fn undo_move(&mut self, task: &str, back: &str) -> Option<Task> {
        self.write_move(task, back, true)
    }

    fn replan(&mut self, item: &str, end: PlanEnd, day: Option<Ymd>) -> Result<(), String> {
        self.write_replan(item, end, day)
    }

    fn panes(&self) -> Vec<Pane> {
        let items: Vec<Value> = [
            ("VEL-29", "Rewrite the Mac app on GPUI", "In Progress", "active", "velocity", "high"),
            ("VEL-30", "Keys and menus", "In Progress", "active", "james", "medium"),
            ("VEL-31", "Themes and zoom", "Todo", "todo", "james", "medium"),
            ("VEL-32", "Accessibility tree", "Todo", "todo", "vel23", "low"),
            ("VEL-33", "Web and video panes", "Backlog", "backlog", "vel29-risks", "high"),
            ("VEL-28", "Spike: thread view", "Done", "done", "vel23", "medium"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (r, t, state, cat, owner, prio))| {
            json!({"id": format!("lin_{i}"), "ref": r, "level": "task", "kind": "task", "title": t, "state": state,
                   "category": cat, "owner": owner, "priority": prio, "rank": format!("a{i}")})
        })
        .collect();
        let linear = json!({"id": "pane_1", "extension": {"id": "linear"}, "open": "board", "title": "Linear", "state": "STATE_OPEN",
            "format": "PANE_FORMAT_BOARD", "snapshot": {"format": "PANE_FORMAT_BOARD", "title": "Linear", "board": {
                "project": {"key": "VEL", "title": "Velocity", "leading_tool": "linear"},
                // Linear's own state names; their categories are projects.md's, as the extension's tracker.toml maps them
                "states": [{"name": "Backlog", "category": "backlog"}, {"name": "Todo", "category": "todo"},
                           {"name": "In Progress", "category": "active"}, {"name": "Done", "category": "done"}],
                "items": items}}});
        let text = |id: &str, md: &str, level: Option<i32>| {
            let mut t = json!({"markdown": md});
            if let Some(l) = level {
                t["heading"] = json!({"level": l});
            }
            json!({"id": id, "text": t})
        };
        let github = json!({"id": "pane_2", "extension": {"id": "github"}, "open": "view", "title": "GitHub", "state": "STATE_OPEN",
            "format": "PANE_FORMAT_BLOCKS", "snapshot": {"format": "PANE_FORMAT_BLOCKS", "title": "GitHub", "blocks": [
                text("block_71", "Pull requests", Some(1)), text("block_72", "3 open, 1 waiting on your review.", None),
                text("block_73", "Review requested", Some(2)), text("block_74", "Move the Mac app to GPUI (skeleton)", None)]}});
        let page = json!({"id": "pane_3", "extension": {"id": "spacesheep"}, "open": "page", "title": "VEL-29 plan", "state": "STATE_OPEN",
            "format": "PANE_FORMAT_PAGE"});
        let video = json!({"id": "pane_4", "extension": {"id": "youtube"}, "open": "video", "title": "Demo cut", "state": "STATE_OPEN",
            "format": "PANE_FORMAT_VIDEO"});
        let away = json!({"id": "pane_5", "extension": {"id": "rota"}, "open": "board", "title": "Rota", "state": "STATE_AWAY",
            "format": "PANE_FORMAT_BLOCKS", "snapshot": {"format": "PANE_FORMAT_BLOCKS", "title": "Rota", "asOf": "2026-11-06T18:00:00Z",
                "blocks": [text("block_81", "Rota: next on call is airlane", None)]}});
        // every kind a blocks pane can hold (the Swift app's 19), as a release extension's pane might send them
        let b = |name: &str, family: Value| {
            let mut v = family;
            v["name"] = json!(name);
            v
        };
        let stat = |title: &str, value: f64, options: Value, tone: &str| {
            json!({"chart": {"type": "TYPE_STAT", "title": title, "tone": tone, "options": options,
                             "data": {"columns": ["value"], "rows": [[value]]}}})
        };
        let release = json!({"id": "pane_6", "extension": {"id": "release"}, "open": "release", "title": "Release 18", "state": "STATE_OPEN",
            "format": "PANE_FORMAT_BLOCKS", "snapshot": {"format": "PANE_FORMAT_BLOCKS", "title": "Release 18", "blocks": [
                b("h", json!({"text": {"markdown": "Release 18", "heading": {"level": 1, "subtitle": "3 of 4 checks passed"}}})),
                b("about", json!({"text": {"markdown": "Builds from main at 7cc2d983."}})),
                b("numbers", json!({"layout": {"stack": {"horizontal": true, "children": [
                    b("tests", stat("Tests", 1584.0, json!({}), "TONE_GOOD")),
                    b("disk", stat("Disk", 62.0, json!({"max": 100.0}), "TONE_WARN")),
                    b("checks", stat("Checks", 3.0, json!({"max": 4.0, "ring": true}), "TONE_UNSPECIFIED"))]}}})),
                b("table", json!({"chart": {"type": "TYPE_TABLE", "title": "Checks", "data": {"columns": ["Check", "Result"],
                    "rows": [["iOS", "pass"], ["Mac", "pass"], ["Android", "fail"]], "rowIds": ["ios", "mac", "android"]}}})),
                b("runs", json!({"chart": {"type": "TYPE_BAR", "title": "Runs", "data": {"columns": ["day", "runs"],
                    "rows": [["Mon", 12], ["Tue", 9], ["Wed", 14]]},
                    "encoding": {"x": {"field": "day", "type": "FIELD_TYPE_NOMINAL"}, "y": {"field": "runs", "type": "FIELD_TYPE_QUANTITATIVE"}}}})),
                b("prs", json!({"list": {"style": "STYLE_ROWS", "items": [
                    {"id": "a", "title": "MB-12 Ship the GPUI app", "subtitle": "In review", "badge": "review"},
                    {"id": "b", "title": "MB-13 Keys and menus", "subtitle": "Merged"}]}})),
                b("log", json!({"list": {"style": "STYLE_TIMELINE", "items": [
                    {"id": "t1", "title": "Tagged v18", "at": "2026-11-07T09:00:00Z"},
                    {"id": "t2", "title": "Notarised", "at": "2026-11-07T09:20:00Z", "tone": "TONE_GOOD"}]}})),
                b("todo", json!({"input": {"checklist": {"items": [{"id": "n", "text": "Release notes", "done": true},
                    {"id": "s", "text": "Screenshots"}], "add": true, "reorder": true, "placeholder": "Add a step"}}})),
                b("code", json!({"code": {"source": {"text": "fn main() {\n    ship();\n}", "language": "rust", "path": "src/main.rs", "firstLine": 1}}})),
                b("diff", json!({"code": {"diff": {"files": [{"path": "Cargo.toml", "status": "modified", "additions": 1, "deletions": 1,
                    "patch": "@@ -1 +1 @@\n-version = \"17.0.0\"\n+version = \"18.0.0\""}]}}})),
                b("shot", json!({"files": {"files": [{"file": {"id": "file_3711"}, "alt": "The release window"}]}})),
                b("tabs", json!({"layout": {"tabs": {"selected": "notes", "tabs": [
                    {"id": "notes", "title": "Notes", "children": [b("notes_text", json!({"text": {"markdown": "Faster start-up."}}))]},
                    {"id": "raw", "title": "Raw", "children": [b("raw_text", json!({"text": {"markdown": "build 1842"}}))]}]}}})),
                b("go", json!({"input": {"actions": {"buttons": [{"id": "ship", "title": "Ship", "tone": "TONE_GOOD"},
                    {"id": "hold", "title": "Hold", "tone": "TONE_BAD", "confirm": "Hold the release?"}]}}})),
                b("form", json!({"input": {"form": {"submit": "Save", "fields": [
                    {"id": "channel", "kind": "KIND_SELECT", "label": "Channel", "choices": ["beta", "stable"], "value": "beta"},
                    {"id": "notify", "kind": "KIND_TOGGLE", "label": "Tell testers", "value": "true"},
                    {"id": "note", "kind": "KIND_TEXT", "label": "Note"}]}}})),
                b("token", json!({"input": {"credential": {"form": "github", "title": "Add a GitHub token", "label": "work"}}})),
                b("crashes", json!({"empty": {"title": "No crashes", "note": "Nothing in the last 24 hours."}}))]}});
        // what a pane's rows, tabs and lists take besides buttons, ticks and forms (VEL-103): a table whose rows tap, a list
        // whose rows tap and offer swipe actions (one opening its link instead), and one with more to load at its end
        let triage = json!({"id": "pane_7", "extension": {"id": "triage"}, "open": "triage", "title": "Triage", "state": "STATE_OPEN",
            "format": "PANE_FORMAT_BLOCKS", "snapshot": {"format": "PANE_FORMAT_BLOCKS", "title": "Triage", "blocks": [
                b("queue", json!({"chart": {"type": "TYPE_TABLE", "title": "Queue", "tap": true, "data": {"columns": ["Issue", "Owner"],
                    "rows": [["MB-40 Crash on launch", "airlane"], ["MB-41 Slow sync", "vel23"]], "rowIds": ["mb40", "mb41"]}}})),
                b("inbox", json!({"list": {"style": "STYLE_ROWS", "tap": true, "items": [
                    {"id": "m1", "title": "Review the release notes", "subtitle": "from velocity",
                     "swipe": [{"id": "done", "title": "Done", "tone": "TONE_GOOD"}, {"id": "archive", "title": "Archive"}]},
                    {"id": "m2", "title": "Read the plan", "link": "https://example.com/plan"}]}})),
                b("older", json!({"list": {"style": "STYLE_ROWS", "more": true, "items": [{"id": "o1", "title": "Last week's notes"}]}}))]}});
        let mut panes = vec![linear, github, page, video, away, triage, release];
        self.apply_taken(&mut panes);
        // the ones asked for (open_pane), each open as a line of text once asked: pane_101 on. Trace's have its blocks
        // (VEL-103): `traces`, the navigator's list (the fixture's traces, more older) and the running one's compact
        // trace; `trace`, the planning thread's trace
        let planning = || -> Value {
            let mut v: Value = serde_json::from_str(TRACE_PLANNING).expect("the planning trace is JSON");
            v["channel"] = json!({"id": "ch_28818"});
            v
        };
        for (i, a) in self.panes_asked.iter().enumerate() {
            let (ext, open) = (a.get("extension").and_then(Value::as_str).unwrap_or_default(), a.get("open").and_then(Value::as_str).unwrap_or_default());
            let blocks = match (ext, open) {
                ("trace", "traces") => {
                    let mut list: Value = serde_json::from_str(TRACES).expect("the traces fixture is JSON");
                    list["more"] = json!(true);
                    let mut live = planning();
                    live["compact"] = json!(true);
                    vec![json!({"name": "traces", "view": {"traces": list}}), json!({"name": "live", "view": {"waterfall": live}})]
                }
                ("trace", "trace") => vec![json!({"name": "fall", "view": {"waterfall": planning()}})],
                _ => vec![text(&format!("block_{}", 900 + i), &format!("{ext}'s {open} pane"), None)],
            };
            panes.push(json!({"id": format!("pane_{}", 101 + i), "extension": {"id": ext}, "open": open, "title": format!("{ext} {open}"),
                "state": "STATE_OPEN", "format": "PANE_FORMAT_BLOCKS", "snapshot": {"format": "PANE_FORMAT_BLOCKS", "title": format!("{ext} {open}"),
                    "blocks": blocks}}));
        }
        // dd-panes (VEL-103): mac-m4's screen, last, so no other pane moves when it's shown
        if self.screen.shown {
            panes.push(pane_control::FixtureScreen::pane());
        }
        panes.into_iter().map(from).collect()
    }

    fn open_pane(&mut self, spec: &serde_json::Map<String, Value>) -> Result<(), String> {
        self.open_tries += 1;
        if let Some(why) = &self.open_refuse {
            return Err(why.clone());
        }
        self.panes_asked.push(spec.clone());
        self.changes += 1;
        Ok(())
    }

    fn pane_input(&mut self, pane: &str, input: PaneInput) -> Result<u64, String> {
        if !self.panes().iter().any(|p| p.id.as_deref() == Some(pane)) {
            return Err(format!("There's no pane {pane}."));
        }
        let waits = (1..=self.pane_inputs.len() as u64).any(|t| {
            let (p, i) = &self.pane_inputs[t as usize - 1];
            p == pane && i.block() == input.block() && self.pane_answer(t) == Some(PaneAnswer::Waiting)
        });
        if waits {
            return Err(WAITS.into());
        }
        let answer = match (&self.pane_refuse, self.pane_lapse) {
            (Some(why), _) => PaneAnswer::Refused(why.clone()),
            (None, true) => PaneAnswer::Lapsed,
            (None, false) => PaneAnswer::Taken,
        };
        self.pane_inputs.push((pane.to_string(), input));
        self.pane_sent.push((std::time::Instant::now(), answer));
        Ok(self.pane_sent.len() as u64)
    }

    fn pane_answer(&self, ticket: u64) -> Option<PaneAnswer> {
        let (at, answer) = self.pane_sent.get((ticket as usize).checked_sub(1)?)?;
        if !self.pane_given.borrow().contains(&ticket) && at.elapsed() < self.pane_delay {
            return Some(PaneAnswer::Waiting);
        }
        self.pane_given.borrow_mut().insert(ticket);
        Some(answer.clone())
    }

    fn terminals_load(&self) -> ListLoad {
        self.load("terminals")
    }

    fn terminals(&self) -> Vec<Terminal> {
        if self.terminals_off {
            return vec![];
        }
        vec![
            from(json!({"id": "term_12", "machine": {"id": "machine_4", "name": "mac-m4"}, "kind": "KIND_SHELL",
                        "folder": "~/vel29", "openedAt": "2026-11-07T08:40:00Z",
                        "device": {"id": "dev_3", "name": "James's MacBook Pro", "current": true}})),
            from(json!({"id": "term_11", "machine": {"id": "machine_2", "name": "jamess-macbook-air"}, "kind": "KIND_SESSION",
                        "agent": {"id": "mem_20805", "name": "velocity"}, "openedAt": "2026-11-07T07:10:00Z"})),
            // on nixos, whose node is offline (`nodes()`): its row is Away
            from(json!({"id": "term_10", "machine": {"id": "machine_3", "name": "nixos"}, "kind": "KIND_SHELL",
                        "folder": "~/pointman", "openedAt": "2026-11-06T21:30:00Z"})),
        ]
    }

    /// the session's canned bytes (an agent's Claude Code, then your typing echoed); the shell has none, so a pane
    /// runs it on a local shell
    fn terminal_stream(&self, id: &str) -> Option<TerminalStream> {
        (id == "term_11").then(|| terminal_stream::canned().0)
    }

    /// the Demo cut pane's, and the screen pane's when it's shown: a test card, as a live pane on this Mac draws one
    fn video_feed(&self, pane: &str) -> Option<std::sync::Arc<dyn VideoFeed>> {
        let screen = self.screen.shown && pane == pane_control::FIXTURE_SCREEN;
        (pane == "pane_4" || screen).then(|| video_feed::still() as std::sync::Arc<dyn VideoFeed>)
    }

    fn pane_control(&self, pane: &str) -> PaneControl {
        self.screen.control(pane)
    }

    fn set_pane_control(&mut self, pane: &str, on: bool) -> Result<(), String> {
        self.changes += 1;
        self.screen.set(pane, on, unix_now())
    }

    fn pane_remote(&mut self, pane: &str, event: RemoteEvent) -> Result<(), String> {
        self.screen.send(pane, event, unix_now())
    }

    fn posts(&self, thread: &str) -> Vec<Post> {
        self.posts.iter().find(|(t, _)| t == thread).map(|(_, p)| p.to_vec()).unwrap_or_default()
    }

    fn posts_shared(&self, thread: &str) -> std::sync::Arc<Vec<Post>> {
        self.posts.iter().find(|(t, _)| t == thread).map(|(_, p)| p.clone()).unwrap_or_default()
    }

    fn posts_loading(&self, thread: &str) -> bool {
        self.posts_coming.iter().any(|t| t == thread)
    }


    /// The thread's newest post once it has a reply (core's `last_post`: none until there's one), its author by the
    /// fixture's members, by id then handle (a post's `author.name` is its handle), then the thread's `linked` ones,
    /// else the post's own name as both.
    fn thread_last_post(&self, thread: &str) -> Option<LastPost> {
        let posts = self.posts_shared(thread);
        let p = posts.iter().max_by_key(|p| p.created_at.as_option().map(|t| (t.seconds, t.nanos)).unwrap_or_default())?;
        let by = p.author.as_option()?;
        let linked = self.context.iter().find(|(t, _)| t == thread).and_then(|(_, c)| c.linked.as_option()).map_or(&[][..], |l| l.members.as_slice());
        let who = self.members.iter().find(|m| m.id == by.id).or_else(|| self.members.iter().find(|m| m.handle == by.name))
            .map(|m| (m.handle.clone(), m.name.clone()))
            .or_else(|| linked.iter().find(|m| m.id == by.id).map(|m| (m.handle.clone(), m.name.clone())))
            .unwrap_or_else(|| (by.name.clone(), by.name.clone()));
        let author_name = if who.1.is_empty() { who.0.clone() } else { who.1 };
        Some(LastPost { author: who.0, author_name, preview: preview_line(&stored_preview(p)), at: p.created_at.as_option().map_or(0, |t| t.seconds) })
    }

    fn today_load(&self) -> ListLoad {
        self.load("today")
    }

    fn projects_load(&self) -> ListLoad {
        self.load("projects")
    }

    fn search(&mut self, query: &str) {
        self.searched.push(query.to_string());
    }

    /// The fixture's own posts, threads, files and tasks with the words (search::search_held), once they're asked
    /// for and unless a test failed the search (`loads["search"]`).
    fn search_results(&self, query: &str) -> Option<SearchResults> {
        let asked = self.searched.iter().any(|q| q == query);
        (asked && self.load("search") == ListLoad::Loaded).then(|| search::search_held(self, query))
    }

    fn search_load(&self, query: &str) -> ListLoad {
        if self.searched.iter().any(|q| q == query) { self.load("search") } else { ListLoad::Loading }
    }

    fn config_load(&self) -> ListLoad {
        self.load("config")
    }

    fn side_posts(&self, thread: &str, root: &str) -> Vec<Post> {
        let main = self.posts_shared(thread);
        let Some(first) = main.iter().find(|p| p.id == root).cloned() else { return vec![] };
        if self.sides_later {
            return vec![first];
        }
        // its replies: those kept with it, and those sent also in the thread (in the main stream too)
        let mut replies: Vec<Post> = main.iter().filter(|p| p.in_thread.as_option().is_some_and(|r| r.id == root)).cloned().collect();
        if let Some((_, _, kept)) = self.sides.iter().find(|(t, r, _)| t == thread && r == root) {
            let more: Vec<Post> = kept.iter().filter(|p| !replies.iter().any(|q| q.id == p.id)).cloned().collect();
            replies.extend(more);
        }
        replies.sort_by_key(|p| p.created_at.as_option().map(|t| (t.seconds, t.nanos)).unwrap_or_default());
        std::iter::once(first).chain(replies).collect()
    }

    fn post_count(&self, thread: &str) -> usize {
        self.posts.iter().find(|(t, _)| t == thread).map_or(0, |(_, p)| p.len())
    }

    fn post_authors(&self, thread: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = vec![];
        for p in self.posts.iter().find(|(t, _)| t == thread).map(|(_, p)| p.as_slice()).unwrap_or(&[]) {
            if let Some(a) = p.author.as_option() {
                let k = (a.id.clone(), a.name.clone());
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
        out
    }

    fn activity(&self, thread: &str) -> Vec<PostActivity> {
        let mut out = self.context.iter().find(|(t, _)| t == thread).map(|(_, r)| r.activity.clone()).unwrap_or_default();
        // a side thread kept here counts its replies, as core's activity would
        for (_, root, replies) in self.sides.iter().filter(|(t, _, _)| t == thread) {
            let last = replies.last();
            let side = json!({"post": {"id": root}, "channel": {"id": thread}, "replies": replies.len(), "lastReply": last.map(|p| json!({"id": p.id})),
                "lastReplyAt": last.and_then(|p| p.created_at.as_option().map(|t| t.seconds)).map(iso),
                "people": last.and_then(|p| p.author.as_option().map(|a| vec![json!({"id": a.id, "name": a.name})])).unwrap_or_default()});
            match out.iter_mut().find(|a| a.post.as_option().is_some_and(|p| &p.id == root)) {
                Some(a) => a.thread = from::<SideThread>(side).into(),
                None => out.push(from(json!({"post": {"id": root}, "thread": side}))),
            }
        }
        out
    }

    fn linked(&self, thread: &str) -> Linked {
        let mut linked =
            self.context.iter().find(|(t, _)| t == thread).and_then(|(_, r)| r.linked.as_option().cloned()).unwrap_or_default();
        // each file its posts show, summed up as core sends them in ListPosts' linked (its name and kind); the posts read
        // where they're kept, not copied (a copy of 1,000 was half of a thread click's frame, VEL-61)
        use pb::__buffa::oneof::block::Family;
        for post in self.posts_shared(thread).iter() {
            for b in &post.blocks {
                let Some(Family::Files(f)) = &b.family else { continue };
                for id in f.files.iter().filter_map(|x| x.file.as_option().map(|r| r.id.clone())) {
                    if linked.files.iter().any(|s| s.id == id) {
                        continue;
                    }
                    if let Some(file) = self.files.file(&id) {
                        linked.files.push(from(json!({"id": id, "name": file.name, "kind": files::kind_name(&file)})));
                    }
                }
            }
        }
        linked
    }

    fn status(&self, thread: &str) -> Vec<StatusLine> {
        if let Some(lines) = self.status_lines.get(thread) {
            return lines.clone();
        }
        let line = |name: &str, state: &str, doing: Option<&str>, since: &str, waiting: &[&str]| -> StatusLine {
            // a wait names the post that set it (MB-1124)
            let post = (!waiting.is_empty()).then(|| json!({"id": "post_38506"}));
            from(json!({"member": {"id": "mem_9", "name": name}, "state": state, "doing": doing, "since": since, "post": post,
                        "waitingOn": waiting.iter().map(|w| json!({"id": "mem_2", "name": w})).collect::<Vec<_>>()}))
        };
        match thread {
            "ch_28818" | "ch_30003" => vec![
                line("vel29-posts", "STATE_WORKING", Some("Writing the chart blocks"), "2026-11-07T08:00:00Z", &[]),
                line("vel29-risks", "STATE_QUIET", Some("Waiting on a build"), "2026-11-07T07:20:00Z", &[]),
                line("vel29-client", "STATE_WAITING", None, "2026-11-07T07:50:00Z", &["james"]),
            ],
            _ => vec![],
        }
    }

    fn present(&self, thread: &str) -> Vec<pb::Presence> {
        self.presence.get(thread).cloned().unwrap_or_default()
    }

    fn thread_runs(&self, thread: &str) -> Vec<pb::Run> {
        self.thread_runs.get(thread).cloned().unwrap_or_default()
    }

    fn image(&self, file: &str) -> Option<Vec<u8>> {
        IMAGES.iter().find(|(id, _)| *id == file).map(|(_, b)| b.to_vec())
    }

    fn reply(&mut self, thread: &str, text: &str) -> Option<Post> {
        self.send(thread, Outgoing { text: text.into(), ..Default::default() }).ok()
    }

    /// The fixture's answers: /token and /member from its own members, the rest a line saying it ran.
    fn run_command(&mut self, command: &str, args: &str, thread: Option<&str>) -> Result<String, SendError> {
        self.runs.push((command.to_string(), args.to_string(), thread.map(str::to_string)));
        let words: Vec<&str> = args.split_whitespace().collect();
        let reply = match (command, words.as_slice()) {
            ("token", ["create", name, ..]) => {
                format!("Token **{name}** made. Copy it now: it isn't shown again.\n\n`pm_fixture_{name}_7f3a9c`")
            }
            ("token", ["revoke", name, ..]) => format!("Token **{name}** revoked."),
            ("token", [] | ["list", ..]) => "Tokens: **laptop-cli** (member, last used today), **ci** (daemon, never used).".into(),
            ("member", [] | ["list", ..]) => {
                let names: Vec<String> = self.members.iter().map(|m| format!("@{}", m.handle)).collect();
                format!("{} members: {}", names.len(), names.join(", "))
            }
            ("member", ["add", who, ..]) => format!("{who} is a member now."),
            ("member", ["remove", who, ..]) => format!("{who} is no longer a member."),
            ("token" | "member", [verb, ..]) => return Err(SendError(format!("/{command} has no {verb}"))),
            _ => format!("/{command} ran."),
        };
        Ok(reply)
    }

    /// MB-1190: the card core makes, in progress, as the post it answers; `refuse_command` turns it down once.
    fn run_form_command(&mut self, command: &str, args: &str, channel: &str, in_thread: Option<&str>) -> Result<String, SendError> {
        self.runs.push((command.to_string(), args.to_string(), Some(in_thread.unwrap_or(channel).to_string())));
        if let Some(why) = self.refuse_command.take() {
            return Err(SendError(why));
        }
        let name = self.extensions().into_iter().find(|e| e.id == command).map(|e| e.name).filter(|n| !n.is_empty()).unwrap_or_else(|| command.to_string());
        let line = format!("/{command} {args}");
        let (form, label) = ext_forms::verb_form(&line, &self.extension_forms(), &self.commands()).map(|(f, l)| (f.form.id, l.unwrap_or_default())).unwrap_or_default();
        let out = Outgoing { text: format!("Adding {label} to {name} (james): in progress."), in_thread: in_thread.map(str::to_string), ..Default::default() };
        let mut post = self.send(channel, out).map_err(|e| SendError(e.0))?;
        post.blocks.push(from(json!({"id": format!("{}-answer", post.id), "extensionAnswer": {"extension": {"id": command}, "name": name,
            "command": format!("{command}.{}", args.split_whitespace().next().unwrap_or_default()), "machine": {"id": "machine_1", "name": "mac-m4"},
            "askedBy": {"id": "mem_2", "name": "james"}, "state": "STATE_RUNNING", "label": label, "form": form, "text": line}})));
        self.put_card(post.clone());
        Ok(post.id)
    }

    /// MB-1190: the card Cancelled, unless it has ended; kept in `cancelled`.
    fn cancel_command(&mut self, post: &str) -> Result<(), String> {
        self.cancelled.push(post.to_string());
        let Some((_, mut p)) = self.find_post(post) else { return Err(format!("no post {post}")) };
        for b in p.blocks.iter_mut() {
            if let Some(pb::__buffa::oneof::block::Family::ExtensionAnswer(a)) = b.family.as_mut() {
                if a.state == pb::extension_answer::State::STATE_RUNNING {
                    a.state = pb::extension_answer::State::STATE_FAILED.into();
                    a.cancelled = Some(true);
                }
            }
        }
        self.put_card(p);
        Ok(())
    }

    fn send(&mut self, thread: &str, out: Outgoing) -> Result<Post, SendError> {
        // dd-tasks: a task's first comment makes its thread, then goes there (tasks.rs)
        if let Some(task) = tasks::task_of(thread) {
            let made = self.discuss(task).map_err(SendError)?;
            return self.send(&made, out);
        }
        if !self.posts.iter().any(|(t, _)| t == thread) {
            return Err(SendError(format!("no channel {thread}")));
        }
        // every file read before anything posts: one that's gone stops the reply, as a failed upload would
        let mut read = vec![];
        for f in &out.files {
            let bytes = f.read().map_err(SendError)?;
            if bytes.len() > FIXTURE_MOST {
                return Err(SendError(format!("{} is too big to upload", f.name)));
            }
            read.push((f.clone(), bytes));
        }
        self.next_post += 1;
        let mut text = out.text.clone();
        for f in &out.files {
            text += &format!("{}\u{1F4CE} {}", if text.is_empty() { "" } else { "\n" }, f.name);
        }
        let mut v = json!({"id": format!("post_{}", self.next_post), "channel": {"id": thread},
            "author": {"id": "mem_2", "name": "james"}, "createdAt": "2026-11-07T09:00:00Z",
            "blocks": [{"id": format!("block_{}", self.next_post), "text": {"markdown": text}}]});
        if let Some(p) = &out.reply_to {
            v["replyTo"] = json!({"id": p});
        }
        if let Some(p) = &out.in_thread {
            v["inThread"] = json!({"id": p});
            v["alsoInChannel"] = json!(out.also_in_channel);
        }
        let post: Post = from(v);
        match &out.in_thread {
            // a side thread's reply: in its side thread, not the main stream (as core keeps it)
            Some(root) => {
                self.side_reply(thread, root, post.clone());
                self.replied_in(root);
            }
            None => {}
        }
        match out.in_thread.is_none() || out.also_in_channel {
            false => {}
            true => {
                if let Some((_, list)) = self.posts.iter_mut().find(|(t, _)| t == thread) {
                    std::sync::Arc::make_mut(list).push(post.clone());
                }
            }
        }
        self.changes += 1;
        if let Some(t) = self.channels.iter_mut().find(|t| t.id == thread) {
            // posting puts you in it; a reply in a thread alone isn't one of its own posts
            t.joined = true;
            if out.in_thread.is_none() || out.also_in_channel {
                t.post_count += 1;
            }
        }
        self.uploads.extend(read.into_iter().map(|(f, b)| (post.id.clone(), f, b)));
        Ok(post)
    }

    fn profile(&self) -> Option<Member> {
        // VEL-105: with the picture set or taken off here (account.rs)
        Some(self.account.profile(self.workspace.me(settings_fixture::profile())))
    }

    fn connection(&self) -> Connection {
        settings_fixture::connection()
    }

    fn devices(&self) -> Vec<Device> {
        self.approvals.devices(settings_fixture::devices())
    }

    fn apps(&self) -> Vec<pb::App> {
        self.account.apps(settings_fixture::apps())
    }

    fn nodes(&self) -> Vec<Node> {
        self.awake.nodes.clone().unwrap_or_else(settings_fixture::nodes)
    }

    fn machine_keys(&self) -> Vec<Machine> {
        // dd-security (VEL-105 step 3): as the Security page's writes left them (security.rs)
        self.fixture_machine_keys()
    }

    fn workspace_status(&self) -> Option<pb::WorkspaceStatus> {
        self.machines.status.clone()
    }

    fn recent_runs(&self) -> Vec<pb::Run> {
        self.machines.runs.clone()
    }

    fn health(&self) -> Option<Vec<pb::Health>> {
        // VEL-105 step 7 (dd-machines): a part fixed, once its machine has reported again (health_fix.rs)
        self.machines.health.clone().map(|h| self.fixes.applied(h))
    }

    fn permission_rules(&self, machine: &str) -> Option<machines::Rules> {
        self.machines.permission_rules(machine)
    }

    fn telemetry_events(&self, events: &str, days: i32) -> Option<Vec<pb::TelemetryEvent>> {
        self.machines.telemetry_events(events, days)
    }

    fn extensions(&self) -> Vec<Extension> {
        self.extensions.clone()
    }

    fn extensions_load(&self) -> ListLoad {
        self.loads.get("extensions").cloned().unwrap_or(ListLoad::Loaded)
    }

    fn reload_extensions(&mut self) {
        self.loads.remove("extensions");
        self.changes += 1;
    }

    fn extension_change(&self, id: &str) -> Option<extensions::Changing> {
        self.agents.changing.get(id).cloned()
    }

    fn market(&self, query: &marketplace::Query) -> marketplace::Answer {
        self.market.answer(query)
    }

    fn market_more(&mut self, _query: &marketplace::Query) {
        self.market.asked_more += 1;
    }

    fn market_retry(&mut self, _query: &marketplace::Query) {
        self.market.retried += 1;
        self.market.load = None;
        self.changes += 1;
    }

    fn market_page(&self, path: &str) -> (Option<marketplace::Detail>, ListLoad) {
        (self.market.details.get(path).cloned(), ListLoad::Loaded)
    }

    fn market_of(&self, publisher: &str) -> Vec<marketplace::Card> {
        self.market.cards.iter().filter(|c| c.publisher == publisher).cloned().collect()
    }

    fn trace_days(&self) -> Option<i32> {
        Some(self.workspace.trace_days)
    }

    fn set_trace_days(&mut self, days: i32) -> Result<(), String> {
        self.write_trace_days(days)
    }

    fn owns_workspace(&self) -> Option<bool> {
        Some(self.workspace.owns())
    }

    fn owner_of_workspace(&self) -> Option<bool> {
        Some(self.workspace.role == pb::member::Role::ROLE_OWNER)
    }

    fn keep_awake(&mut self, machine: &str, edit: awake::Edit) -> Result<(), String> {
        self.awake.write(settings_fixture::nodes, machine, edit)?;
        self.changes += 1;
        Ok(())
    }

    fn awake_phase(&self, machine: &str) -> awake::Phase {
        self.awake.phases.get(machine).cloned().unwrap_or_default()
    }

    fn secrets(&self) -> Vec<pb::Secret> {
        self.vault.clone()
    }

    // VEL-130: the vault's read, as a test sets it (`loads["secrets"]`), an hour ago
    fn secrets_load(&self) -> ListLoad {
        self.load("secrets")
    }

    fn secrets_read_at(&self) -> Option<i64> {
        (self.load("secrets") != ListLoad::Loading).then_some(self.made - 3_600)
    }

    fn reload_secrets(&mut self) {
        self.runs.push(("secrets".into(), "list".into(), None));
    }

    fn links_open(&self) -> LinksOpen {
        self.links_open
    }

    fn today_sections(&self) -> Vec<String> {
        self.today_sections.clone()
    }

    fn sidebar_items(&self) -> Vec<String> {
        self.sidebar_items.clone()
    }

    fn shares_panes(&self) -> Option<bool> {
        self.shares_panes
    }

    fn pins(&self) -> Option<Vec<Pin>> {
        self.pins.clone()
    }

    fn pinned(&self, post: &str) -> Option<bool> {
        self.pins.as_ref()?.iter().find(|p| p.post == post).map(|p| p.side)
    }

    fn pin_post(&mut self, post: &str, side: bool) -> Result<(), String> {
        self.write_pin(post, side)
    }

    fn unpin_post(&mut self, post: &str) -> Result<(), String> {
        self.write_unpin(post)
    }

    fn following(&self, root: &str) -> Option<bool> {
        Some(self.writes.follows.iter().any(|r| r == root))
    }

    fn followed(&self) -> Vec<followed::Followed> {
        self.fixture_followed()
    }

    fn follow(&mut self, root: &str, on: bool) -> Result<(), String> {
        self.write_follow(root, on)
    }

    fn react(&mut self, post: &str, emoji: &str) -> Result<bool, String> {
        self.write_react(post, emoji)
    }

    fn stop_control(&mut self, pane: &str) -> Result<(), String> {
        self.write_stop(pane)
    }

    fn save_mcp_server(&mut self, draft: McpDraft, adding: bool) -> Result<(), String> {
        self.write_mcp_server(draft, adding)
    }

    fn remove_mcp_server(&mut self, name: &str) -> Result<(), String> {
        self.write_remove_mcp_server(name)
    }

    fn store_secret(&mut self, draft: vault::SecretDraft) -> Result<(), String> {
        self.fixture_store_secret(draft)
    }

    fn take_secret_stored(&mut self) -> Option<vault::SecretStored> {
        self.fixture_take_secret()
    }

    /// its nodes' forms, and its own (`extension_forms`: rota's and grok's to start with)
    fn extension_forms(&self) -> Vec<ext_forms::ExtensionForm> {
        let mut forms = ext_forms::all(&self.nodes());
        forms.extend(self.extension_forms.iter().cloned());
        forms
    }

    fn take_refused(&mut self) -> Vec<String> {
        // a keep-awake change's refusal shows on its page (awake_phase), not as a line
        if self.awake.take_turned_down() {
            self.changes += 1;
        }
        let mut lines = self.take_turned_down();
        let flows = self.wf.take_turned_down();
        if !flows.is_empty() {
            self.changes += 1;
        }
        lines.extend(flows);
        lines
    }

    fn today(&self) -> Option<today::Today> {
        if self.today_unread {
            return None;
        }
        Some(self.today.page(&self.today_sections, &self.needs_you(), &|t| self.last_post(t)))
    }

    fn today_input(&mut self, section: &str, block: &str, input: today::TodayInput) -> Result<u64, String> {
        let needs = self.needs_you();
        let last: Vec<(String, Option<today::CardPost>)> = needs.iter().map(|t| (t.id.clone(), self.last_post(&t.id))).collect();
        let lookup = move |t: &str| last.iter().find(|(id, _)| id == t).and_then(|(_, p)| p.clone());
        let id = section.to_string();
        Ok(self.today.send(section, block, input, |f| f.section(&id, &needs, &lookup)))
    }

    fn today_answer(&self, ticket: u64) -> Option<TodayAnswer> {
        self.today.answer(ticket)
    }

    fn todo_days(&self) -> Option<Vec<today::TodoDay>> {
        if self.today_unread {
            return None;
        }
        Some(self.today.days())
    }

    fn todos(&self, day: &str) -> Option<today::ListTodosResponse> {
        self.today.todos(day)
    }

    fn terminal_config(&self) -> TerminalConfig {
        self.terminal_config.clone()
    }

    fn look_config(&self) -> LookConfig {
        self.look_config.clone()
    }

    fn mac_updates(&self) -> bool {
        self.mac_updates
    }

    fn your_keys(&self) -> std::collections::HashMap<String, Vec<String>> {
        self.your_keys.clone()
    }

    fn set_config(&mut self, values: Vec<(String, Value)>) -> Result<(), String> {
        self.write_config(values)
    }

    fn config_value(&self, key: &str) -> Option<Value> {
        self.shown().value(key).filter(|v| !v.is_null())
    }

    fn controlled(&self) -> controlled::Controlled {
        self.controlled.clone()
    }

    /// moves only with what a test brings as the stream would (`set_status`, `arrive`, `edit`)
    fn version(&self) -> u64 {
        // VEL-105 step 7 (dd-machines): and as the fixture's fixes move on their own (health_fix.rs)
        self.changes + self.fixes.moves() + self.tasks_asked.borrow().len() as u64
    }

    fn loaded(&self) -> bool {
        !self.never_loads
    }

    fn post_channel(&self, post: &str) -> Option<String> {
        self.posts
            .iter()
            .find(|(_, ps)| ps.iter().any(|p| p.id == post))
            .map(|(t, _)| t.clone())
            .or_else(|| self.sides.iter().find(|(_, _, ps)| ps.iter().any(|p| p.id == post)).map(|(t, _, _)| t.clone()))
    }

    fn post_own_channel(&self, post: &str) -> Option<String> {
        self.posts.iter().flat_map(|(_, ps)| ps.iter()).chain(self.sides.iter().flat_map(|(_, _, ps)| ps.iter())).find(|p| p.id == post).and_then(own_channel)
    }

    fn post_in_thread(&self, post: &str) -> Option<String> {
        self.sides.iter().find(|(_, _, ps)| ps.iter().any(|p| p.id == post)).map(|(_, r, _)| r.clone()).or_else(|| {
            self.posts.iter().flat_map(|(_, ps)| ps.iter()).find(|p| p.id == post).and_then(|p| p.in_thread.as_option().map(|r| r.id.clone()))
        })
    }

    fn post_gone(&self, post: &str) -> bool {
        self.gone.contains(post)
    }

    fn trace(&self, thread: &str) -> Option<pb::WaterfallView> {
        if thread == "ch_28818" {
            // live, as if its last span had just happened: `started` moves to the fixture's making
            let mut v: Value = serde_json::from_str(TRACE_PLANNING).expect("the planning trace is JSON");
            let last = v["spans"]
                .as_array()
                .map(|s| s.iter().map(|s| s["endMs"].as_i64().unwrap_or(0).max(s["startMs"].as_i64().unwrap_or(0))).max().unwrap_or(0))
                .unwrap_or(0);
            v["started"] = json!(iso(self.made - last / 1000 - 2));
            return Some(from(v));
        }
        if thread == trace_pages::THREAD {
            return Some(trace_pages::page(self.made, 0));
        }
        let row = self.traces(7).items.into_iter().find(|r| r.channel.as_option().is_some_and(|t| t.id == thread))?;
        Some(synth_trace(&row))
    }

    fn trace_before(&self, thread: &str, until_ms: i64) -> TracePage {
        if thread == trace_pages::THREAD { trace_pages::before(self.made, until_ms) } else { TracePage::End }
    }

    fn traces(&self, days: i32) -> pb::TracesView {
        let mut v: pb::TracesView = serde_json::from_str(TRACES).expect("the traces fixture reads as TracesView");
        v.days = days;
        v
    }

    fn telemetry(&self, days: i32, group_by: &str) -> Option<pb::Telemetry> {
        let mut t: pb::Telemetry = serde_json::from_str(TELEMETRY).expect("the telemetry fixture reads as Telemetry");
        t.days = days;
        if days == 1 {
            // Today: a time series' last day only
            for p in t.panels.iter_mut() {
                let c = p.chart.get_or_insert_default();
                let x = c.encoding.as_option().and_then(|e| e.x.as_option()).map(|x| (x.field.clone(), x.r#type.to_i32()));
                let Some((field, 4)) = x else { continue };
                let Some(col) = c.data.as_option().and_then(|d| d.columns.iter().position(|n| *n == field)) else { continue };
                let data = c.data.get_or_insert_default();
                let day = |r: &buffa_types::google::protobuf::ListValue| r.values.get(col).and_then(|v| v.as_str()).map(|s| s[..10.min(s.len())].to_string());
                let last = data.rows.iter().filter_map(day).max();
                data.rows.retain(|r| day(r) == last);
            }
        }
        let _ = group_by; // the fixture is by agent whatever's asked
        if let Some(layout) = &self.layout {
            let mut panels = vec![];
            for place in layout {
                if let Some(mut p) = t.panels.iter().find(|p| p.panel == place.panel).cloned() {
                    p.size = place.size;
                    panels.push(p);
                }
            }
            t.panels = panels;
            t.layout = layout.clone();
        }
        Some(t)
    }

    fn set_telemetry_layout(&mut self, panels: Vec<pb::PanelPlace>) {
        self.layout = if panels.is_empty() { None } else { Some(panels) };
    }

    fn thread_files(&self, thread: &str) -> ListThreadFilesResponse {
        self.fixture_thread_files(thread)
    }

    fn file(&self, id: &str) -> Option<File> {
        self.files.file(id)
    }

    fn file_gone(&self, id: &str) -> bool {
        self.files.file(id).is_none()
    }

    fn notes(&self, file: &str) -> Vec<Note> {
        self.files.notes(file)
    }

    fn add_note(&mut self, req: CreateNoteRequest) -> Option<Note> {
        let me = self.me();
        self.files.add_note(&me, req)
    }

    fn resolve_note(&mut self, note: &str, resolved: bool) -> Option<Note> {
        self.files.resolve_note(note, resolved)
    }

    fn file_posts(&self, file: &str) -> Vec<FilePost> {
        self.fixture_file_posts(file)
    }

    fn folder(&self, path: &str) -> Option<Folder> {
        self.files.folder(path)
    }

    fn media(&self, rendition: &Rendition) -> Option<std::path::PathBuf> {
        self.files.asked(rendition, None);
        if self.media_held.contains(&rendition.sha256) {
            return None;
        }
        self.media_now(rendition)
    }

    /// The fixture has no copies at sizes: the original's bytes, as `media` gives them, the ask logged with its size.
    fn media_sized(&self, rendition: &Rendition, max_px: u32) -> Option<std::path::PathBuf> {
        self.files.asked(rendition, Some(max_px));
        if self.media_held.contains(&rendition.sha256) {
            return None;
        }
        self.media_now(rendition)
    }

    fn media_now(&self, rendition: &Rendition) -> Option<std::path::PathBuf> {
        if self.media_problems.contains_key(&rendition.sha256) || self.media_coming.contains_key(&rendition.sha256) {
            return None;
        }
        self.files.media(rendition)
    }

    fn media_problem(&self, rendition: &Rendition) -> Option<String> {
        self.media_problems.get(&rendition.sha256).cloned()
    }

    fn media_progress(&self, rendition: &Rendition) -> Option<u64> {
        self.media_coming.get(&rendition.sha256).copied()
    }

    fn delete_file(&mut self, file: &str) -> Result<(), String> {
        self.write_delete_file(file)
    }

    fn share_file(&mut self, file: &str, version: Option<&str>, channel: &str, text: &str) -> Result<(), String> {
        self.write_share_file(file, version, channel, text)
    }

    fn create_request(&mut self, kind: &str, params: Value) -> Result<(), String> {
        self.write_create_request(kind, params)
    }

    fn read(&mut self, thread: &str) {
        // VEL-160: what's waiting on you stays, as core keeps it: reading a thread zeroes its counts only
        self.needs_kept();
        if let Some(t) = self.channels.iter_mut().find(|t| t.id == thread) {
            // VEL-197: read, it stays in the Inbox as core keeps it, and the board has changed, as a live one's read says
            if t.unread > 0 || t.mentions > 0 {
                if t.unread > 0 && !self.inbox_read.contains(&t.id) {
                    self.inbox_read.push(t.id.clone());
                }
                self.changes += 1;
            }
            t.unread = 0;
            t.mentions = 0;
        }
    }

    fn read_thread(&mut self, channel: &str, root: &str) {
        let Some((_, r)) = self.context.iter_mut().find(|(t, _)| t == channel) else { return };
        for a in r.activity.iter_mut().filter(|a| a.post.as_option().is_some_and(|p| p.id == root)) {
            if let Some(t) = a.thread.as_option_mut().filter(|t| t.unread > 0) {
                t.unread = 0;
                self.changes += 1;
            }
        }
    }

    fn create_channel(&mut self, name: &str, topic: Option<&str>) -> Result<Channel, String> {
        self.make_channel(name, topic, "")
    }

    /// its files read first (one that's gone stops it, as a failed upload would), each named in the first post as a
    /// reply's are here, and kept with it (`uploads`)
    fn create_channel_with(&mut self, name: &str, topic: Option<&str>, out: &Outgoing, _tickets: &[u64]) -> Result<Channel, String> {
        let mut read = vec![];
        for f in &out.files {
            let bytes = f.read()?;
            if bytes.len() > FIXTURE_MOST {
                return Err(format!("{} is too big to upload", f.name));
            }
            read.push((f.clone(), bytes));
        }
        let mut text = out.text.clone();
        for f in &out.files {
            text += &format!("{}\u{1F4CE} {}", if text.is_empty() { "" } else { "\n" }, f.name);
        }
        let channel = self.make_channel(name, topic, &text)?;
        let first = self.posts.iter().find(|(t, _)| *t == channel.id).and_then(|(_, p)| p.first().map(|p| p.id.clone())).unwrap_or_default();
        self.uploads.extend(read.into_iter().map(|(f, b)| (first.clone(), f, b)));
        Ok(channel)
    }

    fn open_dm(&mut self, handle: &str) -> Result<Channel, String> {
        self.dm_with(handle)
    }

    fn workflows(&self) -> Vec<Workflow> {
        self.wf.list(&workflows::fixture().workflows)
    }

    fn workflows_load(&self) -> ListLoad {
        self.load("workflows")
    }

    fn switch_workflow(&mut self, name: &str, on: bool) -> Result<(), String> {
        self.wf.switch(&workflows::fixture().workflows, name, on)?;
        self.changes += 1;
        Ok(())
    }

    fn test_workflow(&mut self, name: &str, on: Option<bool>) -> Result<u64, String> {
        let graph = workflows::fixture().details.get(name).and_then(|d| d.graph.as_option());
        let t = self.wf.test(graph, name, on);
        self.changes += 1;
        Ok(t)
    }

    fn tested(&self, ticket: u64) -> Option<Result<workflow_writes::DryRun, workflow_writes::Refused>> {
        self.wf.tested(ticket)
    }

    fn delete_workflow(&mut self, name: &str) -> Result<(), String> {
        self.wf.delete(&workflows::fixture().workflows, name)?;
        self.changes += 1;
        Ok(())
    }

    fn workflow(&self, name: &str) -> Option<GetWorkflowResponse> {
        let f = workflows::fixture();
        self.wf.file(&f.workflows, &f.details, name)
    }

    fn workflow_revision(&self, name: &str, revision: i32) -> Option<GetWorkflowResponse> {
        let f = workflows::fixture();
        let mut got = self.wf.revision_of(&f.workflows, &f.details, name, revision)?;
        if let Some(g) = f.kept.get(&(name.to_string(), revision)) {
            got.graph = g.clone().into();
        }
        Some(got)
    }

    fn test_workflow_text(&mut self, name: &str, text: &str) -> Result<u64, String> {
        let t = self.wf.test_text(name, text);
        self.changes += 1;
        Ok(t)
    }

    fn save_workflow(&mut self, name: &str, text: &str, revision: i32) -> Result<u64, String> {
        let me = self.me();
        let t = self.wf.save(&workflows::fixture().workflows, name, text, revision, &me);
        self.changes += 1;
        Ok(t)
    }

    fn reject_workflow(&mut self, name: &str, revision: i32) -> Result<u64, String> {
        let t = self.wf.reject(&workflows::fixture().workflows, name, revision);
        self.changes += 1;
        Ok(t)
    }

    fn saved(&self, ticket: u64) -> Option<Result<Workflow, workflow_writes::Refused>> {
        self.wf.saved(ticket)
    }

    fn workflow_layout(&self, name: &str) -> Option<WorkflowLayout> {
        let f = workflows::fixture();
        f.layouts.get(name).cloned().or_else(|| f.details.contains_key(name).then(WorkflowLayout::default))
    }

    fn workflow_runs(&self, name: &str) -> Vec<WorkflowRun> {
        workflows::fixture().runs.get(name).cloned().unwrap_or_default()
    }

    fn workflow_events(&self, name: &str) -> Vec<WorkflowEvent> {
        workflows::fixture().events.get(name).cloned().unwrap_or_default()
    }

    fn workflow_schema(&self) -> WorkflowSchema {
        workflows::fixture().schema.clone()
    }

    // dd-panes
    fn take_arranged(&mut self) -> Vec<arranged::Arranged> {
        arranged::fixture_take()
    }

    fn arranged_closed(&mut self, spec: &serde_json::Map<String, Value>) {
        arranged::fixture_closed_now(spec);
    }

    /// kept as sent (`layout_saves`), each taken
    fn save_layout(&mut self, root: Value) -> bool {
        self.layout_saves.push(root);
        true
    }

    fn panes_agents(&self) -> bool {
        self.shown().panes_agents
    }

    // dd-tasks
    fn discuss_task(&mut self, task: &str) -> Result<String, String> {
        self.discuss(task)
    }
    // dd-tasks (VEL-104; thread_writes.rs)
    fn started_it(&self, t: &Thread) -> bool {
        thread_writes::started_by(t, &self.me(), Some("mem_2"))
    }
    fn can_archive(&self) -> bool {
        self.workspace.role != pb::member::Role::ROLE_GUEST
    }
    fn stop_sync(&mut self, thread: &str) -> Result<(), String> {
        self.write_stop_sync(thread)
    }
    fn stop_agent(&mut self, thread: &str) -> Result<(), String> {
        self.write_stop_agent(thread)
    }
    fn stop_run(&mut self, thread: &str, run: &str) -> Result<(), String> {
        self.write_stop_run(thread, run)
    }
    fn clear_needs_you(&mut self, post: &str, dismissed: bool) -> Result<(), String> {
        self.write_clear_needs(post, dismissed)
    }
    fn clear_record(&mut self, record: &str, version: i64, done: bool) -> Result<(), String> {
        self.write_clear_record(record, version, done)
    }
    fn find_mention(&mut self, channel: &str) {
        self.find_mention_now(channel)
    }
    fn take_mention(&mut self, thread: &str) -> Option<thread_writes::Found> {
        self.take_mention_now(thread)
    }
    fn find_alerts(&mut self, channel: &str, mentions: bool) {
        self.find_alerts_now(channel, mentions)
    }
    fn take_alerts(&mut self, channel: &str) -> Option<thread_writes::Alerts> {
        self.take_alerts_now(channel)
    }
    fn close_task(&mut self, task: &str, how: task_close::TaskClose) -> Result<(), String> {
        self.write_close(task, &how)
    }
    fn delete_task(&mut self, task: &str) -> Result<(), String> {
        self.write_delete(task)
    }
    fn can_delete_tasks(&self) -> bool {
        self.workspace.owns()
    }
    fn move_to_project(&mut self, task: &str, project: &str, epic: Option<&str>) -> Result<(), String> {
        self.write_move_project(task, project, epic)
    }
    fn rename_channel(&mut self, channel: &str, name: &str) -> Result<(), String> {
        self.write_rename(channel, name)
    }
    fn archive_channel(&mut self, channel: &str) -> Result<(), String> {
        self.write_archive(channel, true)
    }
    fn restore_channel(&mut self, channel: &str) -> Result<(), String> {
        self.write_archive(channel, false)
    }
    fn read_channel(&mut self, channel: &str) -> Result<(), String> {
        self.needs_kept();
        self.fixture_read_channel(channel)
    }
    // vel29-term2 (MB-827; sidebar_groups.rs): your groups, joining and leaving, Browse
    fn create_group(&mut self, name: &str) -> Result<Group, String> {
        self.fixture_create_group(name)
    }
    fn rename_group(&mut self, group: &str, name: &str) -> Result<(), String> {
        self.fixture_rename_group(group, name)
    }
    fn fold_group(&mut self, group: &str, folded: bool) -> Result<(), String> {
        self.fixture_fold_group(group, folded)
    }
    fn delete_group(&mut self, group: &str) -> Result<(), String> {
        self.fixture_delete_group(group)
    }
    fn move_group(&mut self, group: &str, after: Option<&str>) -> Result<(), String> {
        self.fixture_move_group(group, after)
    }
    fn move_channel(&mut self, channel: &str, group: Option<&str>, after: Option<&str>) -> Result<(), String> {
        self.fixture_move_channel(channel, group, after)
    }
    fn join_channel(&mut self, channel: &str) -> Result<(), String> {
        self.fixture_join_channel(channel)
    }
    fn leave_channel(&mut self, channel: &str) -> Result<(), String> {
        self.fixture_leave_channel(channel)
    }
    fn project_channels(&self, project: &str) -> Option<Vec<Channel>> {
        Some(self.fixture_project_channels(&self.key_of(project)))
    }
    fn project_channels_load(&self, _project: &str) -> ListLoad {
        ListLoad::Loaded
    }
    fn browsed(&self, query: &str) -> Option<Vec<Channel>> {
        Some(self.fixture_browse(query))
    }
    fn browse_load(&self, _query: &str) -> ListLoad {
        ListLoad::Loaded
    }
    fn archive_project(&mut self, key: &str, archive: bool) -> Result<(), String> {
        self.write_archive_project(key, archive)
    }
    fn set_project_auto(&mut self, key: &str, on: bool) -> Result<(), String> {
        self.write_auto(key, on)
    }

    // dd-tasks (VEL-104): Pinned's stale banner, as a test sets it (`loads["pins"]`)
    fn pins_load(&self) -> ListLoad {
        self.load("pins")
    }
    // dd-notify
    fn inbox_items(&self) -> Option<Vec<notify::Item>> {
        Some(self.notify_inbox())
    }

    fn asked_items(&self) -> Vec<notify::Item> {
        self.notify_asked().into_iter().filter(|i| self.needs_shown(&i.post)).collect()
    }

    fn needs_items(&self) -> Vec<notify::Item> {
        // VEL-160: a decision answered leaves its row too
        self.notify_needs()
            .into_iter()
            .filter(|i| self.needs_shown(&i.post) && self.channels.iter().any(|t| t.id == i.thread && self.waiting(t)))
            .collect()
    }

    fn need_records(&self) -> Option<Vec<notify::Record>> {
        Some(self.notify_records().into_iter().filter(|r| self.record_shown(&r.id)).collect())
    }

    // dd-files: staged by the file's name (uploads.rs)
    fn start_upload(&mut self, _thread: &str, file: &Attachment) -> Option<u64> {
        self.fixture_start_upload(file)
    }

    fn upload_state(&self, ticket: u64) -> Option<UploadState> {
        self.fixture_upload_state(ticket)
    }

    fn cancel_upload(&mut self, ticket: u64) {
        self.fixture_cancel_upload(ticket)
    }

    // dd-posts (posts.rs)
    fn answer_ask(&mut self, post: &str, choice: Option<i32>, text: Option<&str>) -> Result<(), String> {
        self.fixture_answer(post, choice, text)
    }
    fn answer_refused(&self, post: &str) -> Option<String> {
        self.answers_refused.get(post).cloned()
    }
    fn edit_post(&mut self, post: &str, text: &str) -> Result<(), String> {
        self.fixture_edit(post, text)
    }
    fn delete_post(&mut self, post: &str) -> Result<(), String> {
        self.fixture_delete(post)
    }


    fn member_profile(&self, handle: &str) -> Option<pb::GetProfileResponse> {
        self.profile_of(handle)
    }

    fn task_posts(&self, task: &str) -> Option<Vec<(Post, String)>> {
        self.posts_about(task)
    }

    fn decide_permission(&mut self, post: &str, approve: bool) -> Result<(), String> {
        self.fixture_decide(post, approve)
    }

    // dd-calls (calls_fixture.rs)
    fn calls(&self) -> Option<calls::CallStore> {
        Some(self.calls.store.clone())
    }
    fn start_call(&mut self, thread: &str, agents: &[String]) -> Result<(), String> {
        self.fixture_start_call(thread, agents)
    }
    fn join_call(&mut self, call: &str) -> Result<(), String> {
        self.fixture_join_call(call)
    }
    fn leave_call(&mut self) {
        self.fixture_leave_call()
    }
    fn set_call_muted(&mut self, on: bool) {
        self.fixture_update_me(Some(on), None)
    }
    fn set_call_hand(&mut self, up: bool) {
        self.fixture_update_me(None, Some(up))
    }
    fn invite_to_call(&mut self, agents: &[String], force: bool) -> Result<(), String> {
        self.fixture_invite(agents, force)
    }
    fn show_in_call(&mut self, blocks: Vec<pb::Block>, text: Option<&str>) -> Result<(), String> {
        self.fixture_show(blocks, text)
    }
    fn end_call(&mut self) -> Result<(), String> {
        self.fixture_end_call()
    }
    fn take_call_open(&mut self) -> Option<String> {
        self.calls.store.take_open()
    }
    fn take_call_notice(&mut self) -> Option<String> {
        self.calls.store.take_notice()
    }
    fn call_feed(&self, call: &str) -> Option<std::sync::Arc<dyn CallFeed>> {
        self.fixture_call_feed(call)
    }
    fn share_screen(&mut self) -> Result<(), String> {
        self.fixture_share(pb::call_share::Kind::KIND_SCREEN, "Display 1")
    }
    fn share_camera(&mut self) -> Result<(), String> {
        self.fixture_share(pb::call_share::Kind::KIND_CAMERA, "FaceTime HD Camera")
    }
    fn stop_share(&mut self, share: &str) {
        self.fixture_stop_share(share)
    }
    fn stop_sharing(&mut self) {
        let all: Vec<String> = self.calls.store.my_shares().iter().map(|s| s.id.clone()).collect();
        for id in all {
            self.fixture_stop_share(&id);
        }
    }

    // dd-chips (VEL-102)
    fn secret_chip(&self, post: &str, name: &str) -> secrets::Chip {
        self.reveals.chip(post, name)
    }

    fn reveal_secret(&self, post: &str, name: &str) {
        if let Some(asked) = self.reveals.ask(post, name)
            && !self.reveals_wait
        {
            self.reveals.answer(post, name, asked, Ok(format!("stand-in value of {name}")));
        }
    }

    fn hide_secret(&self, post: &str, name: Option<&str>) {
        self.reveals.hide(post, name);
    }

    fn copy_secret(&self, post: &str, name: &str) -> Option<String> {
        self.reveals.copy(post, name)
    }

    fn secrets_busy(&self) -> bool {
        self.reveals.busy()
    }

    fn task_suggestions(&self, post: &str) -> Option<Vec<post_tasks::Suggestion>> {
        self.fixture_suggestions(post)
    }

    fn link_post(&mut self, post: &str, task: &str) -> Result<(), String> {
        self.fixture_link(post, task, true)
    }

    fn unlink_post(&mut self, post: &str, task: &str) -> Result<(), String> {
        self.fixture_link(post, task, false)
    }
    // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
    fn approvals(&self) -> Vec<approvals::Approval> {
        self.approvals.kept.shown(unix_now() as f64)
    }

    fn approvals_waiting(&self) -> usize {
        self.approvals.kept.waiting(unix_now() as f64)
    }

    fn approve_approval(&mut self, id: &str) -> Result<(), String> {
        self.approvals.approve(id, unix_now() as f64)?;
        self.changes += 1;
        Ok(())
    }

    fn deny_approval(&mut self, id: &str) -> Result<(), String> {
        self.approvals.deny(id, unix_now() as f64)?;
        self.changes += 1;
        Ok(())
    }

    fn dismiss_approval(&mut self, id: &str) {
        self.approvals.kept.dismiss(id);
        self.changes += 1;
    }

    fn let_in_device(&mut self, id: &str) -> Result<(), String> {
        let devices = self.devices();
        self.approvals.let_in(&devices, id)?;
        self.changes += 1;
        Ok(())
    }

    fn not_my_device(&mut self, id: &str) -> Result<(), String> {
        let devices = self.devices();
        self.approvals.not_mine(&devices, id)?;
        self.changes += 1;
        Ok(())
    }

    fn make_pairing(&mut self) -> Result<(), String> {
        let done = self.account.make_pairing(unix_now() as f64);
        self.changes += 1;
        done
    }

    fn pairing(&self) -> Option<Result<account::Pairing, String>> {
        self.account.pairing.clone()
    }

    fn remove_device(&mut self, id: &str) -> Result<(), String> {
        let devices = self.devices();
        self.approvals.remove(&devices, id)?;
        self.changes += 1;
        Ok(())
    }

    fn sign_out_app(&mut self, id: &str) -> Result<(), String> {
        let apps = self.apps();
        self.account.sign_out_app(&apps, id)?;
        self.changes += 1;
        Ok(())
    }

    fn sign_out_here(&mut self) -> Result<(), String> {
        self.account.signed_out_here = true;
        self.account.sign_outs += 1;
        self.changes += 1;
        Ok(())
    }

    // signed out of this Mac (Sign Out of This Mac…): the app asks to sign in again, as after core refused the token
    fn signed_out(&self) -> bool {
        self.account.signed_out_here
    }

    fn sign_outs(&self) -> u64 {
        self.account.sign_outs
    }

    fn set_avatar(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.account.set_avatar(path)?;
        self.changes += 1;
        Ok(())
    }

    fn remove_avatar(&mut self) -> Result<(), String> {
        self.account.avatar = Some(None);
        self.changes += 1;
        Ok(())
    }

    fn panes_blocked(&self) -> Vec<String> {
        self.shown().panes_blocked
    }

    fn change_extension(&mut self, id: &str, change: agents_writes::Change) -> Result<(), String> {
        self.agents.change(id, change)?;
        self.changes += 1;
        Ok(())
    }

    fn install_from_market(&mut self, card: &marketplace::Card, machines: Option<Vec<String>>, allow_unverified: bool) -> Result<(), String> {
        self.agents.change(&card.id, agents_writes::Change::Add(machines.clone()))?;
        self.market.added.push((card.path(), machines, allow_unverified));
        self.changes += 1;
        Ok(())
    }

    fn start_sign_in(&mut self, id: &str) -> Result<(), String> {
        let done = self.agents.start_sign_in(id);
        self.changes += 1;
        done
    }

    fn sign_in(&self) -> Option<(String, Result<agents_writes::SignIn, String>)> {
        self.agents.sign_in.clone()
    }

    fn start_form_sign_in(&mut self, ext: &str, machine: &str, form: &str, label: &str, start: Option<&str>, post: Option<&str>) -> Result<(), String> {
        self.changes += 1;
        self.agents.start_form_sign_in(ext, machine, form, label, start, post)
    }

    fn answer_form_sign_in(&mut self, id: &str, code: &str) -> Result<(), String> {
        self.changes += 1;
        self.agents.answer_form_sign_in(id, code)
    }

    fn form_sign_in(&self) -> Option<Result<agents_writes::FormSignIn, String>> {
        self.agents.form_sign_in.clone()
    }

    fn open_sign_in(&mut self, hash: &str) {
        self.changes += 1;
        self.agents.open_sign_in(hash);
    }

    fn opening_sign_in(&self) -> Option<(String, agents_writes::Opening)> {
        self.agents.opening.clone()
    }

    fn sign_in_summary(&self, id: &str) -> Option<pb::SignInSummary> {
        self.context.iter().filter_map(|(_, r)| r.linked.as_option()).flat_map(|l| &l.sign_ins).find(|s| s.id == id).cloned()
    }
    // ---- end of step 1
    //
    // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
    fn approve_machine_key(&mut self, machine: &str, fingerprint: &str) -> Result<(), String> {
        self.fixture_security(security::Write::Approve { machine: machine.into(), fingerprint: fingerprint.into() })
    }
    fn turn_down_machine_key(&mut self, machine: &str) -> Result<(), String> {
        self.fixture_security(security::Write::TurnDown { machine: machine.into() })
    }
    fn vault_item(&self, name: &str) -> Option<Result<pb::Secret, String>> {
        self.fixture_vault_item(name)
    }
    fn remove_vault_access(&mut self, name: &str, handle: &str) -> Result<(), String> {
        self.fixture_security(security::Write::RemoveAccess { name: name.into(), handle: handle.into() })
    }
    fn revoke_secret(&mut self, name: &str) -> Result<(), String> {
        self.fixture_security(security::Write::Revoke { name: name.into() })
    }
    fn take_security_said(&mut self) -> Option<security::Said> {
        self.fixture_take_security_said()
    }
    // ---- end of step 3
    //
    // ---- VEL-105 step 4: Settings' New Secret…
    fn take_secret_stored_named(&mut self, name: &str) -> Option<vault::SecretStored> {
        self.fixture_take_secret_named(name)
    }
    //
    // ---- VEL-105 step 5: Settings' odds and ends (dd-notify)
    fn share_panes(&mut self, on: bool) -> Result<(), String> {
        self.write_share_panes(on)
    }
    fn media_folders(&self) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        self.media_folders.clone()
    }
    //
    // ---- VEL-105 step 6: Profiles (dd-notify)
    fn set_description(&mut self, text: &str) -> Result<(), String> {
        self.fixture_describe(text)
    }
    fn older_posts(&mut self, handle: &str) -> Result<(), String> {
        self.fixture_older(handle)
    }
    //
    // ---- VEL-105 step 5b, dd-termapp
    /// the fixture's Mac has Ghostty, and Terminal as every Mac has; never asked of macOS, so tests are the same anywhere
    fn terminal_apps(&self) -> Vec<TerminalApp> {
        vec![TerminalApp::Pointman, TerminalApp::Ghostty, TerminalApp::Terminal]
    }
    /// kept for tests to read (`terminal_app_picked`); the fixture opens no terminals, here or outside
    fn set_terminal_app(&mut self, picked: &str) {
        self.terminal_app_picked = picked.to_string();
    }
    // ---- end of step 5b
    //
    // ---- VEL-105 step 6b: an agent's settings on its profile (dd-notify)
    fn agent_settings(&self, handle: &str) -> Option<agent_profiles::AgentRead> {
        Some(self.fixture_agent(handle))
    }
    fn set_agent_notes(&mut self, handle: &str, text: &str) -> Result<(), String> {
        self.fixture_agent_notes(handle, text)
    }
    fn grant_extension(&mut self, handle: &str, id: &str, add: bool) -> Result<(), String> {
        self.fixture_grant(handle, id, add)
    }
    fn update_agent(&mut self, handle: &str, changes: &agent_profiles::AgentChanges) -> Result<(), String> {
        self.fixture_update_agent(handle, changes)
    }
    //
    // ---- VEL-105 step 7, dd-machines: Machines' Fix (health_fix.rs): fake jobs, Updating… then Done; nixos's fail
    fn fix_health(&mut self, fixes: Vec<health_fix::Fix>) -> Result<(), String> {
        self.fixes.ask(fixes);
        self.changes += 1;
        Ok(())
    }
    fn fix_progress(&self) -> std::collections::HashMap<String, health_fix::Progress> {
        self.fixes.progress()
    }
    // (no take_fix_link: the fixture's sign-in says on its row the page it would open, so a stills run opens nothing)
    fn check_health(&mut self) -> Result<(), String> {
        self.fixes.check();
        self.changes += 1;
        Ok(())
    }
    fn checking_health(&self) -> bool {
        self.fixes.checking()
    }
    // ---- end of step 7
}

/// A channel's name as the sidebar says it: its name, or a DM's members.
/// "2026-11-07 08:10", for a post's header
pub fn when(secs: i64) -> String {
    iso(secs)[..16].replace('T', " ")
}

/// Where a fixture's image files are (fixtures/img/file_<id>.png, as the spike had them).
pub fn fixture_image(file_id: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/img").join(format!("{file_id}.png"))
}

pub fn title(c: &Channel) -> String {
    match c.name.as_deref() {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => {
            let names: Vec<String> = c.members.iter().map(|m| m.name.clone()).collect();
            if names.is_empty() { c.id.clone() } else { names.join(", ") }
        }
    }
}

pub fn is_dm(c: &Channel) -> bool {
    c.kind.to_i32() == 2
}

/// The channel core says a post is in (`Post.channel`), when it says one.
pub fn own_channel(p: &Post) -> Option<String> {
    p.channel.as_option().map(|c| c.id.clone()).filter(|c| !c.is_empty())
}

/// A post's text, for a row and the accessibility tree: its text blocks, and a word for the others.
pub fn post_text(p: &Post) -> String {
    use crate::types::pointman::v1::__buffa::oneof::block::Family as F;
    p.blocks
        .iter()
        .map(|b| match &b.family {
            Some(F::Text(t)) => t.markdown.clone(),
            Some(F::Files(_)) => "[image]".into(),
            Some(F::Spawn(_)) => "[spawn]".into(),
            Some(F::Chart(_)) => "[chart]".into(),
            Some(F::Ask(_)) => "[ask]".into(),
            Some(_) => "[block]".into(),
            None => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A post's words as core stores them for its preview (v1/conversations.py's `preview()` of the body): its text, and
/// for a spawn card its status line ("⏳ Spawning patchbay: Claude on mac-m4, working in ~/x.", spawning.py), not
/// `post_text`'s "[spawn]". The fixture's last posts read as a live board's do.
pub fn stored_preview(p: &Post) -> String {
    use crate::types::pointman::v1::__buffa::oneof::block::Family as F;
    let spawn = p.blocks.iter().find_map(|b| match &b.family {
        Some(F::Spawn(s)) => Some(s),
        _ => None,
    });
    match spawn {
        Some(s) if p.blocks.iter().all(|b| !matches!(b.family, Some(F::Text(_)))) => {
            let who = s.agent.as_option().map(|a| a.name.clone()).unwrap_or_default();
            let on = s.machine.as_option().map(|m| m.name.clone()).unwrap_or_default();
            let what = s.label.clone().or_else(|| s.harness.clone()).unwrap_or_default();
            format!("⏳ Spawning {who}: {what} on {on}, working in {}.", s.folder.clone().unwrap_or_default())
        }
        _ => post_text(p),
    }
}

#[cfg(test)]
mod tests {

    /// VEL-207 (cairn's review): a post shown in another channel's list (James's, in nic's) names the channel core gives
    /// it, not the list's.
    #[test]
    fn a_posts_channel_is_its_own_not_the_list_its_in() {
        let mut b = FixtureBoard::new();
        let shown: Post = serde_json::from_value(serde_json::json!({"id": "post_990001", "channel": {"id": "ch_607"}, "blocks": []})).unwrap();
        let (list, ps) = b.posts.first_mut().expect("a channel's list");
        let list = list.clone();
        std::sync::Arc::make_mut(ps).push(shown);
        assert_ne!(list, "ch_607");
        assert_eq!(b.post_own_channel("post_990001").as_deref(), Some("ch_607"), "its own, not {list}'s");
    }
    use super::*;

    /// A spawn card's preview is core's stored status line, as a live board's last post reads; text is itself.
    #[test]
    fn a_spawn_cards_preview_is_cores_status_line_not_a_bracket() {
        let spawn: Post = from(json!({"id": "post_1", "blocks": [{"spawn": {"agent": {"id": "mem_9", "name": "patchbay"},
            "harness": "claude", "label": "Claude", "machine": {"id": "machine_1", "name": "mac-m4"}, "folder": "~/x"}}]}));
        assert_eq!(stored_preview(&spawn), "⏳ Spawning patchbay: Claude on mac-m4, working in ~/x.");
        let text: Post = from(json!({"id": "post_2", "blocks": [{"text": {"markdown": "On it."}}]}));
        assert_eq!(stored_preview(&text), "On it.");
    }

    /// `app.sidebar.items` as SidebarLayout.init reads it: a list's words in order, each once; anything else (or
    /// nothing) is Swift's default. An empty list stays empty: the sidebar shows Today alone then (SidebarLayout.shown).
    #[test]
    fn the_sidebars_items_are_your_settings_else_swifts_default() {
        let words = |v: Vec<&str>| v.into_iter().map(String::from).collect::<Vec<_>>();
        let default = words(vec!["today", "needs_you", "extensions", "pinned", "workflows", "board"]);
        assert_eq!(sidebar_from_config(None), default);
        assert_eq!(sidebar_from_config(Some(&json!("today"))), default, "not a list: the default");
        assert_eq!(
            sidebar_from_config(Some(&json!(["inbox", "today", 3, "inbox", "machines"]))),
            words(vec!["inbox", "today", "machines"]),
            "in your order, each once, words only"
        );
        assert_eq!(sidebar_from_config(Some(&json!([]))), Vec::<String>::new());
        assert_eq!(FixtureBoard::new().sidebar_items().len(), FIXTURE_SIDEBAR.len(), "the fixture's every row");
    }

    #[test]
    fn the_fixture_switch_names_its_modes() {
        assert_eq!(FixtureMode::from_env(None), FixtureMode::Full);
        assert_eq!(FixtureMode::from_env(Some("empty")), FixtureMode::Empty);
        assert_eq!(FixtureMode::from_env(Some(" Loading ")), FixtureMode::Loading);
        assert_eq!(FixtureMode::from_env(Some("")), FixtureMode::Full);
        assert_eq!(FixtureMode::from_env(Some("nope")), FixtureMode::Full);
    }

    /// POINTMAN_NEXT_TERMINALS (Open a terminal's stills): shells has no terminals; loading, none or failed has no
    /// terminals and no nodes, and the load named; unset, the fixture's own.
    #[test]
    fn the_terminals_switch_empties_open_a_terminal_with_the_load_named() {
        assert_eq!(TerminalsLook::from_env(None), TerminalsLook::Listed);
        assert_eq!(TerminalsLook::from_env(Some(" Failed ")), TerminalsLook::Failed);
        assert_eq!(TerminalsLook::from_env(Some("nope")), TerminalsLook::Listed);
        let listed = FixtureBoard::new().with_terminals(TerminalsLook::Listed);
        assert!(!listed.terminals().is_empty() && !listed.nodes().is_empty());
        assert_eq!(listed.terminals_load(), ListLoad::Loaded);
        let shells = FixtureBoard::new().with_terminals(TerminalsLook::from_env(Some("shells")));
        assert!(shells.terminals().is_empty() && !shells.nodes().is_empty(), "shells: the machines, no terminal open");
        for (look, load) in [
            (TerminalsLook::Loading, ListLoad::Loading),
            (TerminalsLook::None, ListLoad::Loaded),
            (TerminalsLook::Failed, ListLoad::Failed { why: "the board answered 503".into(), offline: false }),
        ] {
            let b = FixtureBoard::new().with_terminals(look);
            assert!(b.terminals().is_empty() && b.nodes().is_empty(), "{look:?}: nothing to list");
            assert_eq!(b.terminals_load(), load, "{look:?}");
        }
    }

    /// POINTMAN_NEXT_FIXTURE=empty: no pins, no projects, no channels, and every Today section but the rings
    /// with nothing in it (the todos keep their Add field).
    #[test]
    fn the_empty_fixture_has_nothing_in_its_lists() {
        let b = FixtureBoard::new().with_mode(FixtureMode::Empty);
        assert_eq!(b.pins(), Some(vec![]));
        assert!(b.projects().is_empty());
        assert!(b.channels().is_empty() && b.groups().iter().all(|g| g.channels.is_empty()));
        assert_eq!(b.channels_load(), ListLoad::Loaded, "none, not still coming");
        assert!(b.inbox().is_empty() && b.needs_you().is_empty());
        let page = b.today().expect("read");
        let sections: Vec<serde_json::Value> = page.sections.iter().map(|s| serde_json::to_value(s).unwrap()).collect();
        let ids: Vec<&str> = sections.iter().filter_map(|s| s["id"].as_str()).collect();
        assert_eq!(ids, ["rings", "needs_you", "todos", "done"]);
        assert!(sections[1]["blocks"][0].get("empty").is_some(), "Waiting on you says it's empty");
        let todos = &sections[2]["blocks"][0]["input"]["checklist"];
        assert!(todos["items"].as_array().is_none_or(|a| a.is_empty()) && todos["add"] == true);
        assert!(sections[3]["blocks"][0]["list"]["items"].as_array().is_none_or(|a| a.is_empty()), "nothing done today");
    }

    /// Waiting on you's cards carry who posted (a handle) and when, as core's needs_you items do ("12 min. ago")
    #[test]
    fn todays_cards_say_who_posted_and_when() {
        let b = FixtureBoard::new();
        let page = b.today().expect("read");
        let cards = page.sections.iter().find(|s| s.id == "needs_you").map(|s| serde_json::to_value(s).unwrap()).expect("Waiting on you");
        let items = cards["blocks"][0]["list"]["items"].as_array().cloned().unwrap_or_default();
        assert!(!items.is_empty(), "the fixture has cards: {cards}");
        for i in &items {
            assert!(i["who"]["name"].as_str().is_some_and(|h| !h.is_empty()), "a handle: {i}");
            assert!(i["at"].as_str().is_some_and(|t| t.starts_with("20") && t.ends_with('Z')), "when its post was posted: {i}");
        }
    }

    /// POINTMAN_NEXT_FIXTURE=loading: Today, your todos' days, pins, Machines' status and your channels never read;
    /// the rest as it is.
    #[test]
    fn the_loading_fixture_reads_nothing_yet() {
        let b = FixtureBoard::new().with_mode(FixtureMode::Loading);
        assert!(b.today().is_none() && b.todo_days().is_none() && b.pins().is_none());
        assert!(b.workspace_status().is_none() && b.health().is_none());
        assert!(b.channels().is_empty() && b.groups().is_empty(), "not sent yet");
        assert_eq!(b.projects().len(), 4);
        let loads = (b.today_load(), b.projects_load(), b.channels_load());
        assert_eq!(loads, (ListLoad::Loading, ListLoad::Loading, ListLoad::Loading), "each says it's still coming");
        let full = FixtureBoard::new().with_mode(FixtureMode::Full);
        assert!(full.today().is_some() && full.pins().is_some_and(|p| !p.is_empty()));
        assert_eq!((full.today_load(), full.projects_load()), (ListLoad::Loaded, ListLoad::Loaded));
    }

    #[test]
    fn the_fixture_reads_through_the_api_types() {
        let b = FixtureBoard::new();
        assert_eq!(b.channels().len(), 15);
        assert_eq!(b.channels().iter().filter(|c| is_dm(c)).count(), 2);
        let mut dms: Vec<String> = b.channels().iter().filter(|c| is_dm(c)).map(title).collect();
        dms.sort();
        assert_eq!(dms, ["airlane", "james-briggs"], "a DM is named by who it's with");
        let at = |c: &Channel| c.last_post_at.as_option().map_or(0, |t| t.seconds);
        assert!(b.channels().windows(2).all(|w| at(&w[0]) >= at(&w[1])), "the newest activity first");
        assert_eq!(b.projects().len(), 4);
        assert_eq!(b.members().len(), 10);
        assert_eq!(b.members().iter().filter(|m| m.kind.to_i32() == 3).count(), 2);
        assert_eq!(b.projects()[0].key, "VEL");
        assert_eq!(b.projects()[0].work.as_option().unwrap().title, "Velocity");
        let g = b.groups();
        assert_eq!(g.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["pm-velocity", "pm-pointman", "general", "random"]);
        assert_eq!(g[0].channels.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ch_28818", "ch_17421", "ch_30001", "ch_30002"]);
        let planning = b.channel("ch_28818").expect("by its id");
        assert_eq!((title(&planning).as_str(), planning.group.as_option().map(|g| g.id.as_str())), ("Planning", Some("grp_2")));
        assert!(b.channel("ch_34001").is_some_and(|c| c.group.as_option().is_none()), "in none of them");
        assert_eq!(b.channel("ch_404"), None);
        assert!(b.posts("ch_28818").len() > 50, "the real planning thread");
        assert!(b.posts("ch_17421").len() > 20);
        let tasks = b.tasks("VEL");
        assert_eq!(tasks.len(), 14);
        assert_eq!(tasks[0].r#ref, "VEL-29");
        assert_eq!(b.epics("project_1").len(), 2);
        assert_eq!(b.sprints("VEL")[0].name, "Sprint 12");
        assert_eq!(b.tasks("MB").len(), 3);
        assert_eq!(b.panes()[0].title.as_deref(), Some("Linear"));
    }

    #[test]
    fn the_panes_carry_what_they_last_showed() {
        let panes = FixtureBoard::new().panes();
        assert_eq!(panes.len(), 7);
        let board = serde_json::to_value(panes[0].snapshot.as_option().unwrap().board.as_option().unwrap()).unwrap();
        assert_eq!(board["items"].as_array().unwrap().len(), 6);
        assert_eq!(panes[1].snapshot.as_option().unwrap().blocks.len(), 4);
        assert_eq!(panes[4].state, pb::pane::State::STATE_AWAY);
        assert_eq!(panes[5].snapshot.as_option().unwrap().blocks.len(), 3, "a table and lists that take taps, swipes and more");
        assert_eq!(panes[6].snapshot.as_option().unwrap().blocks.len(), 16, "every kind of block, at the end");
    }

    /// the Release 18 pane's block named `name`, as JSON
    fn release_block(b: &FixtureBoard, name: &str) -> Value {
        let blocks = serde_json::to_value(&b.panes()[6].snapshot.as_option().unwrap().blocks).unwrap();
        blocks.as_array().unwrap().iter().find(|x| x["name"] == json!(name)).cloned().unwrap()
    }

    #[test]
    fn a_panes_inputs_are_logged_answered_after_a_moment_and_applied_once_taken() {
        let mut b = FixtureBoard::new();
        b.pane_delay = std::time::Duration::from_secs(3600);
        let tick = PaneInput::Check { block: "todo".into(), item: "s".into(), done: true };
        let t = b.pane_input("pane_6", tick.clone()).unwrap();
        assert_eq!(b.pane_inputs, vec![("pane_6".to_string(), tick)], "logged as sent");
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Waiting));
        assert_eq!(release_block(&b, "todo")["input"]["checklist"]["items"][1]["done"], json!(null), "not until it's taken");
        b.pane_delay = std::time::Duration::ZERO;
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Taken));
        assert_eq!(release_block(&b, "todo")["input"]["checklist"]["items"][1]["done"], json!(true), "the row is ticked now");

        let mut values = serde_json::Map::new();
        values.insert("channel".into(), json!("stable"));
        values.insert("notify".into(), json!(false));
        values.insert("note".into(), json!("ship it"));
        b.pane_input("pane_6", PaneInput::Submit { block: "form".into(), values }).unwrap();
        let fields = release_block(&b, "form")["input"]["form"]["fields"].clone();
        assert_eq!((fields[0]["value"].clone(), fields[1]["value"].clone(), fields[2]["value"].clone()), (json!("stable"), json!("false"), json!("ship it")));

        b.pane_refuse = Some("Release 18 is already out.".into());
        let t = b.pane_input("pane_6", PaneInput::Check { block: "todo".into(), item: "n".into(), done: false }).unwrap();
        assert_eq!(b.pane_answer(t), Some(PaneAnswer::Refused("Release 18 is already out.".into())));
        assert_eq!(release_block(&b, "todo")["input"]["checklist"]["items"][0]["done"], json!(true), "a refused one changes nothing");
        assert!(b.pane_input("pane_99", PaneInput::Tap { block: "go".into(), value: "ship".into() }).is_err(), "no such pane");
        assert_eq!(b.pane_answer(99), None);
    }

    #[test]
    fn one_input_waits_per_pane_and_block_and_one_never_answered_lapses() {
        let mut b = FixtureBoard::new();
        b.pane_delay = std::time::Duration::from_secs(3600);
        b.pane_lapse = true;
        let tap = PaneInput::Tap { block: "go".into(), value: "ship".into() };
        let t = b.pane_input("pane_6", tap.clone()).unwrap();
        assert_eq!(b.pane_input("pane_6", tap.clone()), Err(WAITS.to_string()), "its block still waits");
        let tick = PaneInput::Check { block: "todo".into(), item: "s".into(), done: true };
        let other = b.pane_input("pane_6", tick).expect("another block of the pane goes");
        assert_eq!(b.pane_inputs.len(), 2, "the refused one wasn't sent");
        b.pane_delay = std::time::Duration::ZERO;
        assert_eq!((b.pane_answer(t), b.pane_answer(other)), (Some(PaneAnswer::Lapsed), Some(PaneAnswer::Lapsed)));
        assert_eq!(release_block(&b, "todo")["input"]["checklist"]["items"][1]["done"], json!(null), "a lapsed tick isn't applied");
        assert!(b.pane_input("pane_6", tap).is_ok(), "once lapsed, the block takes another");
    }

    #[test]
    fn the_fixture_has_what_is_around_its_posts() {
        let b = FixtureBoard::new();
        let a = b.activity("ch_28818");
        assert!(a.iter().any(|a| !a.reactions.is_empty()), "reactions");
        assert!(a.iter().any(|a| a.thread.as_option().is_some()), "side threads");
        assert!(!b.linked("ch_28818").members.is_empty());
        assert!(b.activity("ch_30001").is_empty());
        assert_eq!(b.posts("ch_30003").len(), 11, "every block");
        assert!(b.activity("ch_30003").len() >= 3);
        assert_eq!(b.status("ch_28818").len(), 3);
        assert!(b.status("ch_30001").is_empty());
        assert!(b.image("file_3711").is_some_and(|i| i.starts_with(b"\x89PNG")));
        assert!(b.image("file_1").is_none());
    }

    #[test]
    fn a_terminals_row_opens_only_once_this_macs_device_is_in() {
        let b = FixtureBoard::new();
        let shell = b.terminals().into_iter().find(|t| t.id == "term_12").unwrap();
        // a board that signs nothing (the fixture): every row shows, as before
        assert_eq!(b.device_state(), None);
        assert_eq!(row_action(b.holds_terminal("term_12"), false, b.device_state().as_ref()), RowAction::Show);
        assert_eq!(row_state(&shell, true, false, None), None, "the fixture's rows say only their machine");
        // a live board's
        let waiting = DeviceState::Waiting;
        assert_eq!(row_action(false, false, Some(&waiting)), RowAction::Approve);
        assert_eq!(row_action(false, false, Some(&DeviceState::Registering)), RowAction::Approve);
        assert_eq!(APPROVE, "Approve this Mac in Settings › Devices");
        assert_eq!(row_action(false, false, Some(&DeviceState::In)), RowAction::OpenHere);
        assert_eq!(row_action(true, false, Some(&waiting)), RowAction::Show, "one this app holds shows, whatever the device");
        assert_eq!(row_action(false, false, Some(&DeviceState::Problem("no enclave".into()))), RowAction::Blocked("no enclave".into()));
        assert_eq!(row_state(&shell, false, false, Some(&DeviceState::In)).as_deref(), Some("On James's MacBook Pro"));
        assert_eq!(row_state(&shell, true, false, Some(&DeviceState::In)).as_deref(), Some("Here"));
        let session = b.terminals().into_iter().find(|t| t.id == "term_11").unwrap();
        assert_eq!(row_state(&session, false, false, Some(&DeviceState::In)).as_deref(), Some("Opened elsewhere"));
        assert!(b.open_terminal(&shell).is_err(), "the fixture opens nothing");
    }

    #[test]
    fn the_fixture_has_a_shell_and_a_session_and_a_shell_on_a_machine_thats_away() {
        let b = FixtureBoard::new();
        let t = b.terminals();
        assert_eq!(t.len(), 3);
        assert!(t[0].kind == pb::terminal::Kind::KIND_SHELL);
        assert_eq!(t[0].machine.name, "mac-m4");
        assert_eq!(t[0].folder.as_deref(), Some("~/vel29"));
        assert_eq!(t[1].agent.as_option().map(|a| a.name.as_str()), Some("velocity"));
        assert!(b.terminal_stream("term_12").is_none(), "the shell has no stream: a local one");
        let s = b.terminal_stream("term_11").expect("the session's canned bytes");
        assert!(matches!(s.frames.try_recv(), Ok(TermFrame::Bytes(_))));
        assert_eq!((t[2].id.as_str(), t[2].machine.name.as_str()), ("term_10", "nixos"));
    }

    #[test]
    fn a_terminal_on_a_machine_thats_offline_is_away_and_opens_nothing() {
        let b = FixtureBoard::new();
        let nodes = b.nodes();
        let rows = b.terminals();
        let away: Vec<bool> = rows.iter().map(|t| machine_away(&t.machine, &nodes)).collect();
        assert_eq!(away, [false, false, true], "nixos's node is offline");
        let nixos = &rows[2];
        assert_eq!(row_action(true, true, None), RowAction::Away, "even on a board that signs nothing");
        assert_eq!(row_action(true, true, Some(&DeviceState::In)), RowAction::Away, "even one this app holds");
        assert_eq!(row_action(false, true, Some(&DeviceState::In)), RowAction::Away);
        assert_eq!(row_state(nixos, false, true, None).as_deref(), Some(AWAY));
        assert_eq!(row_state(nixos, false, true, Some(&DeviceState::In)).as_deref(), Some("Away"));
        // back online: as before
        let mut back = nodes.clone();
        back.iter_mut().filter(|n| n.name == "nixos").for_each(|n| n.online = true);
        assert!(!machine_away(&nixos.machine, &back));
        // a machine the board has no node for isn't away; nor is one with any node online
        assert!(!machine_away(&nixos.machine, &[]));
        let mut two = nodes.clone();
        two.push(from(json!({"id": "node_9", "name": "nixos-2", "machine": {"id": "machine_3", "name": "nixos"}, "online": true})));
        assert!(!machine_away(&nixos.machine, &two), "another node on it is online");
        // a ref with only a name matches by name
        let by_name: pb::MachineRef = from(json!({"name": "nixos"}));
        assert!(machine_away(&by_name, &nodes));
    }

    #[test]
    fn counts_and_reading() {
        let mut b = FixtureBoard::new();
        let before = b.counts();
        assert!(before.inbox_unread > 0 && before.needs_you > 0);
        b.read("ch_28818");
        let after = b.counts();
        // what's waiting on you stays, as core keeps it: only answering takes it off (VEL-160)
        assert_eq!((after.needs_you, after.today_waiting), (before.needs_you, before.today_waiting));
        assert!(b.needs_you().iter().any(|t| t.id == "ch_28818"));
        assert_eq!(after.inbox_unread, before.inbox_unread - 2);
        let ch = b.channel("ch_28818").unwrap();
        assert_eq!((ch.unread, ch.mentions), (0, 0));
    }

    /// VEL-160: Waiting on you's card for a thread with a decision in a side thread is the decision's, as core's is:
    /// who asks, the question, and a link to it (it was the thread's last main-stream post)
    #[test]
    fn a_cards_post_is_the_decision_waiting_even_in_a_side_thread() {
        let mut b = FixtureBoard::new();
        let root = b.posts("ch_35001")[0].id.clone();
        b.add_side("ch_35001", &root, 1, "velocity", |_| "Same build on the m4.".into());
        let ask = b.add_side_ask("ch_35001", &root, "loupe", "**Which build goes on the m4 tonight?**", &["This one", "Wait"]);
        let card = b.last_post("ch_35001").unwrap();
        assert_eq!((card.id.as_str(), card.author.as_str(), card.text.as_str()), (ask.as_str(), "loupe", "**Which build goes on the m4 tonight?**"));
        // answered, the card's the thread's last post again
        b.answer_ask(&ask, Some(1), None).unwrap();
        assert_ne!(b.last_post("ch_35001").unwrap().id, ask);
    }

    /// VEL-160: a decision waits on you, its thread read or not, until it's answered: then its thread leaves Needs you,
    /// with its row and the counts
    #[test]
    fn a_decision_waits_on_you_until_its_answered_not_until_its_read() {
        let mut b = FixtureBoard::new();
        let before = b.counts();
        let ask = b.add_ask("ch_35001", "loupe", "Which build goes on the m4?", &["This one", "Wait"]);
        assert!(b.needs_items().iter().any(|i| i.post == ask), "its Needs you row");
        b.read("ch_35001");
        assert!(b.needs_you().iter().any(|t| t.id == "ch_35001"), "read, still waiting on you");
        assert!(b.needs_items().iter().any(|i| i.post == ask), "its row stays");
        assert_eq!(b.counts().needs_you, before.needs_you);
        b.answer_ask(&ask, Some(1), None).unwrap();
        assert!(b.needs_you().iter().all(|t| t.id != "ch_35001"), "answered: off Needs you");
        assert!(b.needs_items().iter().all(|i| i.thread != "ch_35001"), "and its row");
        assert_eq!(b.counts().needs_you, before.needs_you - 1);
    }

    #[test]
    fn replying_adds_a_post() {
        let mut b = FixtureBoard::new();
        let n = b.posts("ch_30001").len();
        let p = b.reply("ch_30001", "hello").unwrap();
        assert_eq!(post_text(&p), "hello");
        assert_eq!(b.posts("ch_30001").len(), n + 1);
        assert!(b.reply("ch_nope", "x").is_none());
    }

    #[test]
    fn the_commands_read_through_the_api_types() {
        let b = FixtureBoard::new();
        let cmds = b.commands();
        assert!(cmds.len() >= 10, "{}", cmds.len());
        let spawn = cmds.iter().find(|c| c.name == "spawn").unwrap();
        assert!(spawn.usage.starts_with("/spawn <name>") && !spawn.summary.is_empty());
        assert!(cmds.iter().find(|c| c.name == "token").unwrap().private, "run for you, never posted");
        assert_eq!(cmds.iter().find(|c| c.name == "agent").unwrap().verbs[0].name, "add");
    }

    #[test]
    fn a_reply_stores_its_files_and_a_gone_one_stops_it() {
        let mut b = FixtureBoard::new();
        let dir = std::env::temp_dir().join(format!("next-board-send-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let on_disk = dir.join("notes.txt");
        std::fs::write(&on_disk, b"hello").unwrap();
        let file = |name: &str, source: Source, bytes: usize| Attachment { name: name.into(), mime: "text/plain".into(), bytes, source };
        let pasted = file("pasted.png", Source::Bytes(std::sync::Arc::from(&[1u8, 2, 3][..])), 3);
        let n = b.posts("ch_30001").len();
        let out = Outgoing { text: "two files".into(), files: vec![file("notes.txt", Source::Path(on_disk.clone()), 5), pasted], ..Default::default() };
        let post = b.send("ch_30001", out).unwrap();
        assert_eq!(b.posts("ch_30001").len(), n + 1);
        let up: Vec<_> = b.uploads().iter().map(|(p, f, bytes)| (p.as_str(), f.name.as_str(), bytes.clone())).collect();
        assert_eq!(up, [(post.id.as_str(), "notes.txt", b"hello".to_vec()), (post.id.as_str(), "pasted.png", vec![1, 2, 3])]);
        // a file gone since it was attached: nothing posts, and the error names it
        let gone = Outgoing { text: "x".into(), files: vec![file("gone.txt", Source::Path(dir.join("gone.txt")), 1)], ..Default::default() };
        assert_eq!(b.send("ch_30001", gone).unwrap_err().0, "couldn't read gone.txt: it's gone");
        assert_eq!(b.posts("ch_30001").len(), n + 1);
        assert_eq!(b.uploads().len(), 2);
        assert!(b.send("ch_nope", Outgoing { text: "x".into(), ..Default::default() }).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moving_a_task_changes_its_state_and_dates() {
        let mut b = FixtureBoard::new();
        let t = b.move_task("VEL-40", "In progress").unwrap();
        let w = t.work.as_option().unwrap();
        assert_eq!(w.state.as_option().unwrap().name, "In progress");
        assert!(w.started_at.is_set() && !w.closed_at.is_set());
        let t = b.move_task("task_1840", "Done").unwrap();
        assert!(t.work.as_option().unwrap().closed_at.is_set());
        assert_eq!(t.work.as_option().unwrap().revision, 3);
        assert!(b.move_task("VEL-40", "Nowhere").is_none());
        assert!(b.move_task("VEL-999", "Done").is_none());
    }

    #[test]
    fn settings_data_reads_through_the_api_types() {
        let b = FixtureBoard::new();
        let me = b.profile().unwrap();
        assert_eq!(me.handle, "james");
        assert_eq!(me.role, pb::member::Role::ROLE_OWNER, "the workspace's owner, unless a test makes you a member");
        assert!(b.connection().live);
        let devices = b.devices();
        assert_eq!(devices.len(), 4);
        assert_eq!(devices.iter().filter(|d| d.current).count(), 1);
        assert!(devices.iter().any(|d| d.state == pb::device::State::STATE_WAITING));
        assert_eq!(b.apps().len(), 3);
        let nodes = b.nodes();
        assert_eq!(nodes.len(), 3);
        assert!(nodes[0].awake.as_option().unwrap().holding);
        assert!(!nodes[2].online);
        let keys = b.machine_keys();
        assert!(keys.iter().any(|m| m.state == pb::machine::State::STATE_CHANGED && m.approved_fingerprint.is_some()));
        let ext = b.extensions();
        assert!(ext.len() >= 8);
        let resolve = ext.iter().find(|e| e.id == "resolve").unwrap();
        assert_eq!(resolve.nodes[0].state.as_deref(), Some("failed"));
        assert_eq!(resolve.nodes[0].machine.as_option().unwrap().name, "mac-m4");
        assert!(ext.iter().any(|e| e.kind == pb::extension::Kind::KIND_PROFILE));
    }

    #[test]
    fn the_workspaces_trace_days_and_the_vaults_names_read_through_the_api_types() {
        let b = FixtureBoard::new();
        assert_eq!(b.trace_days(), Some(90));
        let vault = b.secrets();
        assert_eq!(vault.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["GRAFANA_API_KEY", "rota.work", "YOUTUBE_OAUTH", "NEW_TOKEN"]);
        assert_eq!(vault[1].kind, pb::secret::Kind::KIND_ENV);
        assert_eq!(vault[1].keys, ["ROTA_USER", "ROTA_PASSWORD"]);
        assert!(vault[2].expired && vault[2].expires_at.is_set());
        assert_eq!(vault[0].log[0].detail.as_deref(), Some("curl -H @grafana.hdr https://grafana.example/api"));
        // a board that hasn't them: not loaded, none
        struct Bare;
        impl Board for Bare {
            fn me(&self) -> String { String::new() }
            fn counts(&self) -> Counts { Counts::default() }
            fn projects(&self) -> Vec<Project> { vec![] }
            fn channels(&self) -> Vec<Channel> { vec![] }
            fn groups(&self) -> Vec<Group> { vec![] }
            fn inbox(&self) -> Vec<Thread> { vec![] }
            fn needs_you(&self) -> Vec<Thread> { vec![] }
            fn tasks(&self, _: &str) -> Vec<Task> { vec![] }
            fn panes(&self) -> Vec<Pane> { vec![] }
            fn posts(&self, _: &str) -> Vec<Post> { vec![] }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> { None }
            fn read(&mut self, _: &str) {}
        }
        assert_eq!((Bare.trace_days(), Bare.secrets().len()), (None, 0));
        assert_eq!(Bare.thread_last_post("ch_1"), None, "no last post: the row shows how the thread starts");
        assert_eq!((Bare.channels_load(), Bare.today_load(), Bare.projects_load()), (ListLoad::Loaded, ListLoad::Loaded, ListLoad::Loaded));
    }

    /// A channel's row says its newest post ("Airlane: Notarised and live."), from ListChannels' `linked`: the author's
    /// handle and name, the first line of the words, when. A channel with no posts has none (core's `last_post` is unset
    /// until there's one), and one that arrives is the last post at once.
    #[test]
    fn a_channels_last_post_is_its_newest_with_its_authors_handle_and_name() {
        let mut b = FixtureBoard::new();
        let release = LastPost { author: "airlane".into(), author_name: "Airlane".into(), preview: "Notarised and live.".into(), at: 1_793_962_800 };
        assert_eq!(b.thread_last_post("ch_31001"), Some(release), "2026-11-06T11:00:00Z, the second of two");
        assert_eq!(b.thread_last_post("ch_31002").map(|p| p.preview).as_deref(), Some("Where do node settings live?"), "its one post");
        let empty = b.create_channel("Empty", None).unwrap();
        assert_eq!(b.thread_last_post(&empty.id), None, "no posts");
        assert_eq!(b.thread_last_post("ch_nope"), None);
        // the real planning thread: its newest post, its author as the members say them
        let planning = b.thread_last_post("ch_28818").expect("a planning reply");
        let newest = b.posts("ch_28818").iter().map(|p| p.created_at.as_option().map_or(0, |t| t.seconds)).max().unwrap();
        assert_eq!(planning.at, newest);
        assert!(!planning.author.is_empty() && !planning.author_name.is_empty(), "{planning:?}");
        let long = format!("\n  \n  {}  \nthe second line", "word ".repeat(40));
        b.arrive(from(json!({"id": "post_99", "channel": {"id": "ch_31001"}, "author": {"id": "mem_20805", "name": "velocity"},
            "createdAt": "2026-11-08T09:30:00Z", "blocks": [{"id": "block_99", "text": {"markdown": long}}]})));
        let got = b.thread_last_post("ch_31001").unwrap();
        assert_eq!((got.author.as_str(), got.author_name.as_str(), got.at), ("velocity", "Velocity", 1_794_130_200), "by id: {got:?}");
        assert_eq!(got.preview, "word ".repeat(24).trim_end(), "its first line with words, cut at 120");
        assert_eq!(got.preview.chars().count(), 119);
    }

    #[test]
    fn a_post_previews_as_its_first_line_with_words_at_most_120_chars() {
        assert_eq!(preview_line("Looks good.\nShip it."), "Looks good.");
        assert_eq!(preview_line("\n\n   \n  Hi  \nthere"), "Hi");
        assert_eq!(preview_line(""), "");
        let long = "é".repeat(200);
        assert_eq!(preview_line(&long).chars().count(), PREVIEW_CHARS, "cut by characters, not bytes");
    }

    /// The fixture's lists are loaded unless a test says otherwise (`loads`, keyed `channels`, `today`,
    /// `projects`), so the sidebar's loading, failed and offline looks can be drawn without a board.
    #[test]
    fn the_fixtures_lists_are_loaded_unless_a_test_sets_them() {
        let mut b = FixtureBoard::new();
        assert_eq!((b.channels_load(), b.today_load(), b.projects_load()), (ListLoad::Loaded, ListLoad::Loaded, ListLoad::Loaded));
        let off = ListLoad::Failed { why: "can't reach https://pointman.ai".into(), offline: true };
        let refused = ListLoad::Failed { why: "page.limit: 1 to 100".into(), offline: false };
        b.loads.insert("channels".into(), ListLoad::Loading);
        b.loads.insert("today".into(), off.clone());
        b.loads.insert("projects".into(), refused.clone());
        assert_eq!(b.channels_load(), ListLoad::Loading);
        assert_eq!((b.today_load(), b.projects_load()), (off, refused));
        assert_eq!(b.channels().len(), 15, "your channels still show");
    }

    #[test]
    fn terminal_panes_settings_read_app_toml_words_as_app_config_swift_does() {
        let v = |j: Value| j.as_object().cloned().unwrap();
        assert_eq!(TerminalConfig::from_config(&v(serde_json::json!({}))), TerminalConfig::default(), "nothing set: app.toml's defaults");
        assert_eq!(TerminalConfig::default(), TerminalConfig { on_exit: OnExit::Close, theme: "auto".into(), opacity: 1. });
        let set = TerminalConfig::from_config(&v(serde_json::json!({
            "app.panes.terminal.on_exit": "retry", "app.panes.terminal.theme": "amber", "app.panes.terminal.opacity": 0.6
        })));
        assert_eq!(set, TerminalConfig { on_exit: OnExit::Retry, theme: "amber".into(), opacity: 0.6 });
        let odd = TerminalConfig::from_config(&v(serde_json::json!({
            "app.panes.terminal.on_exit": "explode", "app.panes.terminal.theme": "", "app.panes.terminal.opacity": 0.01
        })));
        assert_eq!(odd, TerminalConfig { on_exit: OnExit::Close, theme: "auto".into(), opacity: 0.1 }, "another word, none, too see-through");
        assert_eq!(TerminalConfig::from_config(&v(serde_json::json!({"app.panes.terminal.opacity": 7}))).opacity, 1.);
        assert_eq!(TerminalConfig::from_config(&v(serde_json::json!({"app.panes.terminal.opacity": "half"}))).opacity, 1.);
        assert_eq!(fixture().borrow().terminal_config(), TerminalConfig::default());
        let retry = fixture_with(|f| f.terminal_config.on_exit = OnExit::Retry);
        assert_eq!(retry.borrow().terminal_config().on_exit, OnExit::Retry);
        assert!(fixture().borrow().mac_updates(), "app.mac.updates is on unless you turn it off");
        assert!(!fixture_with(|f| f.mac_updates = false).borrow().mac_updates());
    }

    #[test]
    fn look_settings_read_app_toml_words_as_app_config_swift_does() {
        let v = |j: Value| j.as_object().cloned().unwrap();
        let look = |j: Value| LookConfig::from_config(&v(j));
        assert_eq!(look(serde_json::json!({})), LookConfig { bar: PaneBar::Hover, opacity: 1., blur: 0., vignette: 0., hints: true }, "app.toml's defaults");
        assert_eq!(
            look(serde_json::json!({"app.panes.bar": "hidden", "app.panes.opacity": 0.6, "app.panes.blur": 0.25, "app.vignette": 0.35})),
            LookConfig { bar: PaneBar::Hidden, opacity: 0.6, blur: 0.25, vignette: 0.35, hints: true }
        );
        assert_eq!(look(serde_json::json!({"app.panes.bar": "always"})).bar, PaneBar::Always);
        assert!(!look(serde_json::json!({"app.keyboard_hints": false})).hints, "turned off");
        let odd = look(serde_json::json!({"app.panes.bar": "sometimes", "app.panes.opacity": 0.01, "app.panes.blur": 3, "app.vignette": -2}));
        assert_eq!(odd, LookConfig { bar: PaneBar::Hover, opacity: 0.1, blur: 1., vignette: 0., hints: true }, "another word, too see-through, past the most, below none");
        assert_eq!(look(serde_json::json!({"app.vignette": 4, "app.panes.opacity": "half"})), LookConfig { vignette: 1., ..Default::default() });
        assert_eq!(PaneBar::ALL.map(PaneBar::word), ["always", "hover", "hidden"]);
        assert_eq!(fixture().borrow().look_config().bar, PaneBar::Always, "the fixture's panels show their bars");
    }

    #[test]
    fn where_web_links_open_reads_app_toml_words_and_a_post_finds_its_thread() {
        assert_eq!(LinksOpen::from_config(Some("browser")), LinksOpen::Browser);
        assert_eq!(LinksOpen::from_config(Some("pane")), LinksOpen::Pane);
        assert_eq!(LinksOpen::from_config(Some("safari")), LinksOpen::Pane, "another word: the default");
        assert_eq!(LinksOpen::from_config(None), LinksOpen::Pane, "not set: app.toml's default");
        let b = FixtureBoard::new();
        assert_eq!(b.links_open(), LinksOpen::Pane);
        let first = b.posts("ch_28818")[0].id.clone();
        assert_eq!(b.post_channel(&first).as_deref(), Some("ch_28818"));
        assert_eq!(b.post_channel("post_1"), None, "not on this board");
        let set = fixture_with(|f| f.links_open = LinksOpen::Browser);
        assert_eq!(set.borrow().links_open(), LinksOpen::Browser);
    }

    #[test]
    fn traces_and_telemetry_read_through_the_api_types() {
        let mut b = FixtureBoard::new();
        let list = b.traces(7);
        assert_eq!(list.items.len(), 14);
        assert_eq!(list.items[0].title, "Planning");
        assert_eq!(list.items[0].state, pb::waterfall_view::State::STATE_LIVE);
        assert!(list.items[0].agents.iter().any(|a| a.name == "vel29-trace"));
        let live = b.trace("ch_28818").unwrap();
        assert_eq!(live.spans.len(), 554);
        assert_eq!(live.state, pb::waterfall_view::State::STATE_LIVE);
        let last = live.spans.iter().map(|s| s.end_ms.unwrap_or(s.start_ms).max(s.start_ms)).max().unwrap();
        let started = live.started.as_option().unwrap().seconds;
        assert!((unix_now() - (started + last / 1000)).abs() < 10, "live now");
        let made = b.trace("ch_38611").unwrap();
        assert_eq!(made, b.trace("ch_38611").unwrap(), "the same every time");
        assert!(made.spans.iter().any(|s| s.kind == pb::waterfall_view::span::Kind::KIND_TOOL));
        assert!(b.trace("ch_nope").is_none());

        let t = b.telemetry(7, "agent").unwrap();
        assert_eq!(t.panels.len(), 20);
        assert_eq!(t.panels[0].panel, "tokens");
        assert_eq!(t.available.len(), 25);
        let rows = |t: &pb::Telemetry, p: &str| t.panels.iter().find(|x| x.panel == p).unwrap().chart.data.rows.len();
        let today = b.telemetry(1, "agent").unwrap();
        assert!(rows(&today, "tokens_by_day") < rows(&t, "tokens_by_day"));
        assert_eq!(rows(&today, "woken_runs"), rows(&t, "woken_runs"), "not a time series");
        b.set_telemetry_layout(vec![from(json!({"panel": "cpu", "size": "PANEL_SIZE_FULL"})), from(json!({"panel": "tokens", "size": "PANEL_SIZE_SMALL"}))]);
        let t = b.telemetry(7, "agent").unwrap();
        assert_eq!(t.panels.iter().map(|p| p.panel.as_str()).collect::<Vec<_>>(), ["cpu", "tokens"]);
        assert_eq!(t.panels[0].size, pb::PanelSize::PANEL_SIZE_FULL);
    }

    #[test]
    fn the_workflows_read_through_the_api_types() {
        use crate::types::pointman::v1::{WorkflowTriggerKind, workflow_run::State};
        let b = FixtureBoard::new();
        let all = b.workflows();
        assert_eq!(all.len(), 14);
        let cve = all.iter().find(|w| w.name == "cve-scan-fix").unwrap();
        assert_eq!(cve.trigger.as_known(), Some(WorkflowTriggerKind::WORKFLOW_TRIGGER_KIND_SCHEDULE));
        assert_eq!(cve.last_run.as_ref().and_then(|s| s.as_known()), Some(State::STATE_FAILED));
        assert_eq!(cve.switched_on_by.as_option().unwrap().name, "james");
        let gtm = all.iter().find(|w| w.name == "gtm-traffic-refresh").unwrap();
        assert_eq!((gtm.revision, gtm.live_revision), (14, Some(13)), "a draft waits");
        let manual = all.iter().find(|w| w.name == "release-core").unwrap();
        assert_eq!(manual.manual.as_option().unwrap().inputs.len(), 2);

        let got = b.workflow("cve-scan-fix").unwrap();
        let graph = got.graph.as_option().unwrap();
        assert_eq!(graph.nodes.len(), 13);
        assert_eq!(graph.wires.iter().filter(|w| w.derived).count(), 7);
        assert!(graph.nodes[1].with.as_option().is_some_and(|w| !w.fields.is_empty()), "a node's literals");
        let row_only = b.workflow("release-apps").expect("its file, made up from its row (workflow_writes.rs)");
        assert!(row_only.graph.as_option().is_none(), "a list row: no graph");
        assert!(row_only.file.as_option().is_some_and(|f| f.text.starts_with("name = \"release-apps\"\non = true")), "{:?}", row_only.file);

        let runs = b.workflow_runs("cve-scan-fix");
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].state.as_known(), Some(State::STATE_FAILED));
        assert!(runs[0].error.as_deref().unwrap().contains("mac-m4"));
        assert_eq!(runs[3].log[2].did.as_deref(), Some("posted post 39568"));
        let carried = runs[3].wires.iter().find(|w| w.wire.as_option().unwrap().from == "say.post").unwrap();
        assert!(carried.value.as_option().is_some(), "a data wire's value");
        assert!(runs[3].wires[0].value.as_option().is_none(), "a run-order wire has none");
        let waiting = &b.workflow_runs("release-push-checks")[0];
        assert_eq!(waiting.waiting.as_option().unwrap().step, "checks");

        let events = b.workflow_events("release-push-checks");
        assert_eq!(events.len(), 5);
        assert!(!events[0].matched && events[2].matched);
        assert_eq!(events[2].run.as_option().unwrap().id, "flowrun_421");

        assert_eq!(b.workflow_layout("keys-smoke-daily").unwrap().nodes.len(), 1);
        assert_eq!(b.workflow_layout("canary").unwrap().nodes.len(), 0, "none placed: the app lays it out");
        let schema = b.workflow_schema();
        assert_eq!(schema.nodes.len(), 20);
        assert!(schema.nodes.iter().find(|k| k.kind == "field").unwrap().pure);
    }

    #[test]
    fn command_args_offer_verbs_choices_and_flags() {
        let b = FixtureBoard::new();
        let values = |cmd: &str, typed: &str| -> Vec<String> { b.command_args(cmd, typed).into_iter().map(|c| c.value).collect() };
        assert_eq!(values("token", ""), ["list", "create", "revoke"], "the verbs first");
        assert_eq!(values("token", "cr"), ["create"]);
        assert!(values("token", "create").is_empty(), "the word as typed isn't offered again");
        assert!(values("token", "create ci").is_empty(), "a name: nothing to pick from");
        assert_eq!(values("token", "create ci "), ["member", "reader", "projects", "daemon", "admin"], "that verb's arguments");
        assert_eq!(values("token", "create ci re"), ["reader"]);
        assert!(values("token", "revoke ci ").is_empty(), "revoke has no role");
        assert!(values("spawn", "").is_empty(), "a new agent's name: nothing to pick from");
        assert_eq!(values("spawn", "scout "), ["claude", "claude:opus", "claude:haiku", "codex", "--profile"], "then flags too");
        assert_eq!(values("spawn", "scout claude:"), ["claude:opus", "claude:haiku"]);
        assert_eq!(values("spawn", "scout claude m"), ["mac-m4"]);
        assert_eq!(values("spawn", "scout claude mac-m4 "), ["~/vel29", "~/pointman", "--profile"], "that machine's folders");
        assert_eq!(values("spawn", "scout claude nixos ~"), ["~/src"]);
        assert_eq!(values("spawn", "scout --profile "), ["loupe", "shipwright"], "a flag's value");
        assert_eq!(values("spawn", "scout --profile loupe "), ["claude", "claude:opus", "claude:haiku", "codex"], "a flag given isn't offered again");
        assert_eq!(b.command_args("token", "")[0].hint, "", "a verb's summary is its hint");
        assert_eq!(b.command_args("spawn", "scout claude mac-m4 ~/v")[0].hint, "folder", "else the argument's hint or name");
        assert!(values("nope", "").is_empty());
    }

    #[test]
    fn private_commands_run_and_never_post() {
        let mut b = FixtureBoard::new();
        let cmds = b.commands();
        assert_eq!(private_command("/token create ci", &cmds), Some("token".into()));
        assert_eq!(private_command("  /MEMBER list\n", &cmds), Some("member".into()));
        assert_eq!(private_command("/pair", &[]), Some("pair".into()), "known before the list has come");
        assert_eq!(private_command("/spawn scout", &cmds), None, "posted, as usual");
        assert_eq!(private_command("hello /token", &cmds), None);
        assert_eq!(private_command("/secrets list", &cmds), Some("secrets".into()), "its typed verbs are run");
        assert_eq!(private_command("/secrets share KEY", &cmds), None, "its chip is a post");
        assert_eq!(private_command("/secrets", &cmds), None);
        let posts = b.posts("ch_28818").len();
        let reply = b.run_command("token", "create ci", Some("ch_28818")).unwrap();
        assert!(reply.contains("`pm_fixture_ci_7f3a9c`"), "{reply}");
        assert!(b.run_command("member", "", None).unwrap().contains("@velocity"));
        assert_eq!(b.run_command("token", "bogus", None), Err(SendError("/token has no bogus".into())));
        assert_eq!(b.posts("ch_28818").len(), posts, "nothing posted");
        assert_eq!(b.runs[0], ("token".into(), "create ci".into(), Some("ch_28818".into())));
    }

    #[test]
    fn sending_carries_its_target_and_files() {
        let mut b = FixtureBoard::new();
        let to = b.posts("ch_30001")[0].id.clone();
        let out = Outgoing {
            text: "see".into(),
            reply_to: Some(to.clone()),
            files: vec![Attachment { name: "a.png".into(), mime: "image/png".into(), bytes: 3, source: Source::Bytes(std::sync::Arc::from(&[1u8, 2, 3][..])) }],
            ..Default::default()
        };
        let p = b.send("ch_30001", out).unwrap();
        assert_eq!(post_text(&p), "see\n\u{1F4CE} a.png");
        assert_eq!(p.reply_to.as_option().map(|r| r.id.clone()), Some(to.clone()));
        let side = b.send("ch_30001", Outgoing { text: "aside".into(), in_thread: Some(to.clone()), ..Default::default() }).unwrap();
        assert_eq!(side.in_thread.as_option().map(|r| r.id.clone()), Some(to));
    }

    /// A side thread, as core keeps it: the post first, then its replies, oldest first; a reply sent there stays out
    /// of the main stream; one sent also in the thread is in both; the root's activity counts its replies.
    #[test]
    fn a_side_thread_is_its_post_then_its_replies_out_of_the_main_stream() {
        let mut b = FixtureBoard::new();
        let root = b.posts("ch_30001")[0].id.clone();
        let main = b.posts("ch_30001").len();
        b.add_side("ch_30001", &root, 3, "loupe", |i| format!("reply {i}"));
        let mine = b.send("ch_30001", Outgoing { text: "mine".into(), in_thread: Some(root.clone()), ..Default::default() }).unwrap();
        let side = b.side_posts("ch_30001", &root);
        let words: Vec<String> = side.iter().map(post_text).collect();
        assert_eq!(side[0].id, root, "the post first");
        assert_eq!(&words[1..], ["reply 0", "reply 1", "reply 2", "mine"], "then its replies, oldest first");
        assert_eq!(b.posts("ch_30001").len(), main, "none in the main stream");
        assert!(!b.posts("ch_30001").iter().any(|p| p.id == mine.id));
        let count = b.activity("ch_30001").iter().find(|a| a.post.as_option().is_some_and(|p| p.id == root)).and_then(|a| a.thread.as_option().map(|s| s.replies));
        assert_eq!(count, Some(4), "its activity counts the replies");
        let mut also: Post = from(json!({"id": "post_also", "channel": {"id": "ch_30001"}, "author": {"id": "mem_2", "name": "james"},
            "createdAt": "2026-11-07T10:00:00Z", "inThread": {"id": root}, "alsoInChannel": true, "blocks": []}));
        also.also_in_channel = true;
        b.arrive(also);
        assert!(b.posts("ch_30001").iter().any(|p| p.id == "post_also"), "also in the thread: in the main stream");
        assert_eq!(b.side_posts("ch_30001", &root).iter().filter(|p| p.id == "post_also").count(), 1, "and once in the side thread");
        assert!(b.side_posts("ch_30001", "post_none").is_empty(), "no such post: nothing");
        // one sent here to both, as the reply box sends it
        let n = (b.posts("ch_30001").len(), b.channel("ch_30001").unwrap().post_count);
        let both = b.send("ch_30001", Outgoing { text: "both".into(), in_thread: Some(root.clone()), also_in_channel: true, ..Default::default() }).unwrap();
        assert!(both.also_in_channel && b.posts("ch_30001").iter().any(|p| p.id == both.id));
        assert!(b.side_posts("ch_30001", &root).iter().any(|p| p.id == both.id));
        assert_eq!((b.posts("ch_30001").len(), b.channel("ch_30001").unwrap().post_count), (n.0 + 1, n.1 + 1), "one of its posts too");
    }

    #[test]
    fn timestamps() {
        assert_eq!(when(1_793_000_000), "2026-10-26 07:33");
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_793_000_000), "2026-10-26T07:33:20Z");
    }
}
