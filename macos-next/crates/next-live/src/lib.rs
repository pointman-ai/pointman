//! `LiveBoard`: the app's `Board` over a real board. Every `Board` method is sync and cheap, so they read a cache;
//! two plain threads keep it: one loads what the app asks for (channels, a channel's threads, a thread's posts, a
//! project's tasks…) through `pointman_client::Client::call`, the other follows `Client::events` and applies what
//! happens. `refresh()` reloads everything. `version()` goes up with each change, for a view to see that it should
//! draw again. Nothing here needs tokio: the client does its own I/O on its own runtime, and its futures are
//! `futures::executor::block_on`'d on these two threads.

#[macro_use(eprintln)]
extern crate next_board;

mod ahead;
mod at_work;
mod awake;
mod config_writes;
mod copies;
/// MB-1125: what Next shows, kept on this Mac, so it paints at launch before core answers
mod disk;
mod create;
mod file_writes;
mod files;
mod agent_shell;
mod layout;
mod pane_open;
pub mod local;
mod keep;
mod locks;
#[cfg(test)]
mod stable_tests;
mod mcp_writes;
mod market;
mod media;
/// the Inbox, Needs you, Asked of you and records item by item (VEL-82)
mod notify;
pub mod open;
/// VEL-176: how long a thread's or a side thread's first open waited for its posts, said in the log
mod open_timer;
/// A pane's edits applied the one way core, the node and the Swift app apply them: the node's own file, shared as it is,
/// with its test of every case in proto/fixtures/panes/edits.json.
#[path = "../../../../node/src/extensions/pane_edits.rs"]
mod pane_edits;
mod panes;
mod pins;
pub mod places;
mod posts;
mod project_channels;
mod post_tasks;
mod search;
// dd-chips (VEL-102): a secret's value revealed to this device
pub mod secret_reveal;
mod settings;
mod sidebar_writes;
mod sides;
mod sign_in_cards;
mod profiles;
mod task_close;
mod task_writes;
mod tasks;
mod thread_writes;
mod today;
pub mod board;
pub mod sign_in;
pub mod test_board;
pub mod terminal;
pub mod workspaces;
mod telemetry;
mod drafts;
mod traces;
mod workflow_writes;
mod writes;
mod warm;
// dd-panes (VEL-103): a screen pane's Mac controlled from here
mod pane_control;
// dd-files: a secret stored from the app (VaultWrite)
mod vault_write;
// dd-files
mod image_prep;
mod note_writes;
mod uploads;
mod video_prep;
mod video;
mod sound;
// dd-calls (VEL-109): core's calls, their events, this device's call pane
mod calls;
// dd-calls-media (VEL-109): a call pane's direct path, its feed and its sound
mod call_feed;
mod call_path;
mod iroh_path;
mod call_share;
mod call_sound;
// ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
mod approvals;
// ---- end of step 1
//
// ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
mod security;
// ---- end of step 3
//
// ---- VEL-105 step 5b, dd-termapp: Settings › Terminals › Open terminals in
mod terminal_apps;
mod outside;
// ---- end of step 5b
//
// ---- VEL-105 step 7, dd-machines (dd/settings-machines): Machines' parts and fixes
mod health_fix;
// ---- end of step 7
/// The API's types where the node's files look for them (`crate::types`), for `pane_edits`.
mod types {
    pub use pointman_types::*;
}

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::Duration;

use locks::Mutex;

use futures::StreamExt;
use next_board::{
    Board, Channel, Counts, DeviceState, Group, KeyCheck, LastPost, ListLoad, Node, Outgoing, Pane, PaneAnswer, PaneInput, Post, PostActivity, Project, SendError,
    Task, Terminal, Epic, TerminalStream, Thread, pb,
};
use next_device::DeviceKey;
use next_device::trust::MachineTrust;
use pointman_client::{Client, Heard, Upstream, Writes};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// What the loader is asked for. A set, so asking twice is once.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Everything,
    Lists,
    /// a channel that isn't in your list (GetChannel)
    Channel(String),
    /// your groups (ListGroups; sidebar_writes.rs)
    Groups,
    /// the channels you're not in, with these words (BrowseChannels; sidebar_writes.rs)
    Browse(String),
    /// a project's channels, by its id or key (ListChannels' `item`; project_channels.rs)
    ProjectChannels(String),
    Posts(String),
    /// MB-1125: a thread's next page older than the oldest post held (scrolled to its top), or every page back to this
    /// post (a link to it)
    OlderPosts(String, Option<String>),
    Tasks(String),
    /// dd-tasks (VEL-164): one task by its id or ref that no held list has, for a link or a search result (GetTask)
    Task(String),
    /// a project's epics (task_writes.rs)
    Epics(String),
    /// dd-tasks (VEL-104): the open initiatives, for the Roadmap's headings (ListInitiatives; task_close.rs)
    Initiatives,
    /// dd-tasks (VEL-104): a run a link names, not among the recent ones (GetRun; task_close.rs)
    Run(String),
    Attention,
    Read(String),
    /// a post's thread read, all of it (UpdateThreadReadState): its channel, its first post
    ReadThread(String, String),
    /// your terminals open now (ListTerminals)
    Terminals,
    /// the workspace's nodes, online or not (ListNodes)
    Nodes,
    /// this Mac's device as core has it now (ListDevices)
    Device,
    /// the workspace's own settings: its trace_days (GetWorkspace)
    Workspace,
    /// the vault's items by name (ListSecrets)
    Secrets,
    /// your settings as this device has them: where web links open (GetConfig)
    Config,
    /// your pinned posts and side threads (ListPostPins)
    Pins,
    /// Today as core builds it (GetToday, today.rs), when the screen first asks and when core says it changed
    Today,
    /// VEL-218: your todos' days (ListTodoDays) and one day's todos (ListTodos), for Today's history
    TodoDays,
    Todos(String),
    /// the thread a post is in, for a link that names the post alone (GetPost)
    PostThread(String),
    /// a post's side thread (thread, root): ListPosts with `in_thread` (sides.rs)
    Side(String, String),
    /// MB-1056: a post's sign-ins as core has them now (GetPost; sign_in_cards.rs)
    SignIns(String),
    /// the side threads you follow (ListFollows; writes.rs)
    Follows,
    /// everyone in the workspace (ListMembers), when first asked for (create.rs)
    Members,
    /// everything added to the workspace: extensions, MCP servers, harnesses, profiles (ListExtensions; mcp_writes.rs)
    Extensions,
    /// the workspace's workflows (ListWorkflows; workflow_writes.rs), when first asked for
    Workflows,
    /// a workflow's newest revision (GetWorkflow)
    Workflow(String),
    /// a kept revision of a workflow's file (GetWorkflow {revision}): (name, revision)
    WorkflowRevision(String, i32),
    /// what a workflow can say: its triggers', steps' and nodes' fields (GetWorkflowSchema), when first asked for
    WorkflowSchema,
    /// what a workflow's trigger saw lately, newest first (ListWorkflowEvents): the editor's Filter's sample events
    WorkflowEvents(String),
    /// a thread's files (ListChannelFiles; files.rs)
    ThreadFiles(String),
    /// a file, its notes and the posts it's on (GetFile, ListNotes, ListFilePosts; files.rs)
    File(String),
    /// posts, threads, files and tasks with these words (SearchPosts; search.rs)
    Search(String),
    /// this device's layout in core (GetPaneLayout; layout.rs)
    Layout,
    /// dd-tasks: someone's profile, by handle (GetProfile; profiles.rs)
    Profile(String),
    /// dd-tasks: the posts about a task outside its thread (ListPosts {task, elsewhere}; tasks.rs)
    TaskPosts(String),
    /// dd-posts (VEL-101): core's tasks for a post's Link to Task… (SuggestTasks; post_tasks.rs)
    Suggest(String),
    /// VEL-105 step 6: their next page of posts on their profile, by handle (GetProfile {page: {after}}; profiles.rs)
    Older(String),
    /// VEL-105 step 6b: an agent's settings, by handle (GetAgent; profiles.rs)
    Agent(String),
    /// VEL-105 step 7 (dd-machines): every machine's parts (ListHealth {all}; health_fix.rs)
    Health,
    /// VEL-145: who's in a thread, its status lines and its runs (GetThread {include_runs}; at_work.rs)
    AtWork(String),
    Stop,
}

#[derive(Default)]
struct State {
    me: String,
    me_id: String,
    channels: Vec<Channel>,
    projects: Vec<Project>,
    panes: Vec<Pane>,
    /// how the last ListChannels went (`channels_load`); None: core hasn't answered yet (Loading)
    channels_load: Option<ListLoad>,
    /// your groups and Browse channels (sidebar_writes.rs)
    sidebar: sidebar_writes::Kept,
    /// projects' channels, by the project as asked (project_channels.rs)
    project_channels: project_channels::Kept,
    /// channel id -> its newest post as its row says it, from ListChannels' `linked` (`thread_last_post`)
    last_posts: HashMap<String, LastPost>,
    /// how the last ListProjects went (`projects_load`); None: core hasn't answered yet (Loading)
    projects_load: Option<ListLoad>,
    posts: HashMap<String, Arc<Vec<Post>>>,
    /// dd-tasks: profiles by handle, once read (profiles.rs)
    profiles: HashMap<String, pb::GetProfileResponse>,
    /// VEL-105 step 6b: agents' settings by handle, once read (GetAgent; profiles.rs)
    agents_read: HashMap<String, next_board::agent_profiles::AgentRead>,
    /// dd-tasks: the posts about a task elsewhere, by the task as asked, each with its thread's title (tasks.rs)
    task_posts: HashMap<String, Vec<(Post, String)>>,
    /// thread id -> what's around its main stream's posts (ListPosts' activity): reactions, side threads' lines, refs
    activity: HashMap<String, Vec<PostActivity>>,
    /// VEL-145: thread id -> who's in it, its status lines and its runs, once read (at_work.rs)
    at_work: HashMap<String, at_work::Kept>,
    /// root post id -> its side thread, once loaded (sides.rs)
    sides: HashMap<String, sides::Side>,
    /// MB-1056: the sign-ins posts name, by id, for their cards (sign_in_cards.rs)
    sign_ins: HashMap<String, pb::SignInSummary>,
    /// the side replies already counted on their root's line, so one that comes twice (sent here, then its event) counts once
    side_counted: HashSet<String>,
    tasks: HashMap<String, Vec<Task>>,
    /// thread ids, as the inbox and Needs you list them
    inbox: Vec<String>,
    needs_you: Vec<String>,
    /// the same lists item by item, with Asked of you and Needs you's records (notify.rs)
    attention: notify::Kept,
    /// channels that aren't in your list, read one by one (GetChannel): the Inbox's, a link's, one you've left
    extra: HashMap<String, Channel>,
    /// channels core didn't give (gone, or not yours to see), so they aren't asked for again until a full load
    channels_gone: HashSet<String>,
    /// your terminals open now, from all your devices
    terminals: Vec<Terminal>,
    /// the workspace's nodes: whether each is online says whether its machine's terminals are Away
    nodes: Vec<Node>,
    /// how the last ListTerminals and ListNodes went (`terminals_load`); None: core hasn't answered yet (Loading)
    terminals_load: Option<ListLoad>,
    nodes_load: Option<ListLoad>,
    loaded: bool,
    error: Option<String>,
    asked: BTreeSet<Want>,
    /// threads shown from their newest page whose older pages are coming on the fill lane (`posts_loading` says so)
    filling: BTreeSet<String>,
    /// threads whose first post is held: no older page to read (MB-1125)
    complete: BTreeSet<String>,
    /// MB-1125: threads and side threads (by root) shown from this Mac's copy, which the stream keeps up to date; a
    /// gap in it empties this, and the full load reads them again (disk.rs)
    cached: BTreeSet<String>,
    /// the last event applied, kept with the copy so the next launch's stream goes on from it (disk.rs); None from
    /// a gap until the full load has read everything again (`regap`)
    event: Option<String>,
    regap: bool,
    /// threads and side threads (by root) whose last read failed, or that the copy showed and none has read since: as
    /// unsure as one on its way, till a read of it succeeds (disk.rs)
    failed_reads: BTreeSet<String>,
    /// MB-1125: side threads read before they're opened, and what each open was shown from (warm.rs)
    warm: warm::Warm,
    /// how many days the workspace keeps agents' runs' words, 0 for good; None until core has said
    trace_days: Option<i32>,
    /// and its name (MB-1226)
    workspace_name: Option<String>,
    /// whether you're the workspace's owner or an admin (GetWorkspace's `role`); None until core has said
    owns_workspace: Option<bool>,
    /// whether you're its owner (a machine's settings are its approver's and the owners'); None until core has said
    owner_of_workspace: Option<bool>,
    /// machines' keep-awake changes, as their pages show them (awake.rs)
    awake: awake::AwakeState,
    /// the workflows, their files, and dry runs' answers (workflow_writes.rs)
    flows: workflow_writes::FlowsState,
    /// the vault's items: names, kinds, notes, expiry (never a value)
    secrets: Vec<pb::Secret>,
    /// VEL-130: how the last ListSecrets went (None: no answer yet, Loading), and when the list was read
    secrets_load: Option<ListLoad>,
    secrets_at: Option<i64>,
    /// your `app.links.open` (GetConfig)
    links_open: next_board::LinksOpen,
    /// your `app.today.sections` (GetConfig); None until core has said
    today_sections: Option<Vec<String>>,
    /// Today as core built it (GetToday); None until it's read
    today: Option<pb::Today>,
    /// how the last GetToday went (`today_load`); None: core hasn't answered yet (Loading)
    today_load: Option<ListLoad>,
    /// VEL-218: what came of Today's inputs, by ticket (from 1)
    today_answers: Vec<next_board::today::TodayAnswer>,
    /// VEL-218: your todos' days (ListTodoDays) and days' todos (ListTodos), once read; dropped when Today changes
    todo_days: Option<Vec<pb::TodoDay>>,
    todos: HashMap<String, pb::ListTodosResponse>,
    /// your `app.panes.terminal.*` (GetConfig); app.toml's defaults until core has said
    terminal_config: next_board::TerminalConfig,
    /// your `app.panes.bar`, `app.panes.opacity` and `app.vignette` (GetConfig); app.toml's defaults until core has said
    look_config: next_board::LookConfig,
    /// your `app.mac.updates` (GetConfig); None until core has said (on, app.toml's default)
    mac_updates: Option<bool>,
    /// your `app.keys.*` that are lists (GetConfig, and again on `config.updated`); until core has said, the ones this
    /// Mac kept from it (`start_with_keys`), else none
    your_keys: std::collections::HashMap<String, Vec<String>>,
    /// your settings as core last said them (GetConfig, UpdateConfig): the version a change goes at, where each key
    /// comes from, this device's name; None until core has said
    config: Option<config_writes::Config>,
    /// who controls a machine's panes from another device, as `pane.controlled` said (the banner's, EXT-60)
    controlled: next_board::controlled::Controlled,
    /// dd-panes (VEL-103): each screen pane's control from here, by pane: asked for, held, or why not (pane_control.rs)
    controls: HashMap<String, next_board::PaneControl>,
    /// this Mac's device's `shares`, as ListDevices has it; None until it's listed
    shares_panes: Option<bool>,
    /// VEL-105 step 5: this Mac's device's id in core (ListDevices, by its fingerprint), for Share panes
    this_device: Option<String>,
    /// post id -> its thread, as GetPost said; None: core didn't give one (gone, not yours), so it isn't asked again
    post_threads: HashMap<String, Option<String>>,
    /// post id -> the post whose side thread it's in, as GetPost said (only side threads' posts)
    post_sides: HashMap<String, String>,
    /// your pins, the newest first (ListPostPins); None until core has said
    pins: Option<Vec<next_board::Pin>>,
    /// the roots whose side threads you follow (ListFollows); None until core has said
    follows: Option<Vec<String>>,
    /// the same, as the Threads list shows them (next_board::followed)
    followed: Option<Vec<next_board::followed::Followed>>,
    /// lines for writes core turned down, each put back already (writes.rs), until the app takes them
    refused: Vec<String>,
    /// MB-944: post id -> why core turned down your answer to its ask, said on its card (posts.rs `turned_down`)
    asks_refused: HashMap<String, String>,
    /// dd-files: what the secrets stored came to, not yet taken (vault_write.rs)
    secrets_stored: Vec<next_board::vault::SecretStored>,
    /// everyone in the workspace (ListMembers); None until it's asked for and core has said
    members: Option<Vec<pb::Member>>,
    /// the members ListPosts' pages linked (posts' authors, despawned agents too), by id: one set for every thread, so
    /// it's no bigger than the workspace (`linked`)
    linked_members: HashMap<String, pb::MemberSummary>,
    /// task id -> the move core answered its last move from here with, for Undo (UndoMove; task_writes.rs)
    moves: HashMap<String, String>,
    /// project (as asked) -> its epics (ListEpics)
    epics: HashMap<String, Vec<Epic>>,
    /// everything added to the workspace (ListExtensions), MCP servers' saves shown at once; None until core has said
    extensions: Option<Vec<pb::Extension>>,
    /// VEL-189: how the last ListExtensions went (None: no answer yet, Loading)
    extensions_load: Option<ListLoad>,
    /// thread id -> its files, as ListChannelFiles gave them (files.rs)
    thread_files: HashMap<String, pb::ListChannelFilesResponse>,
    /// file id -> it, its notes and the posts it's on, as last read (files.rs)
    files: HashMap<String, files::Read>,
    /// the last few searches, by their words (search.rs)
    searches: search::Searches,
    /// this device's layout in core, and what agents changed in it (layout.rs)
    layout: layout::Layout,
    /// answers and your posts' edits and deletes on their way, and the "/" list (posts.rs)
    post_writes: posts::PostWrites,
    /// dd-posts (VEL-101): post id -> core's tasks for its Link to Task…, best first (post_tasks.rs)
    suggestions: HashMap<String, Vec<next_board::post_tasks::Suggestion>>,
    /// dd-tasks (VEL-104): Open the Mention's finds (thread_writes.rs)
    lists: thread_writes::Kept,
    /// dd-tasks (VEL-104): the open initiatives once read, for the Roadmap (task_close.rs)
    initiatives: Option<Vec<next_board::pb::Initiative>>,
    /// dd-tasks (VEL-104): runs links named, as GetRun answered (task_close.rs)
    runs_asked: HashMap<String, Result<next_board::pb::Run, String>>,
    /// dd-tasks (VEL-104): how the last ListPostPins went, for Pinned's stale banner (pins.rs)
    pins_load: Option<ListLoad>,
    // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
    /// approvals and the let-in sheet's devices (approvals.rs)
    approvals: approvals::Approvals,
    // ---- end of step 1
    //
    // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
    /// the Security page's machine keys, items' pages and writes (security.rs)
    security: security::Security,
    // ---- end of step 3
    //
    // ---- VEL-105 step 7, dd-machines: the machines' parts and their fixes (health_fix.rs)
    health: health_fix::Health,
    // ---- end of step 7
}

struct Shared {
    state: Mutex<State>,
    version: AtomicU64,
    stopped: AtomicBool,
    /// VEL-170, MB-1200: the full loads failed in a row (`load_again`'s wait grows with them); 0: the last got through
    load_tries: AtomicU32,
    wants: Mutex<Sender<Want>>,
    /// what a screen waits on (a thread's posts and side threads, a channel's threads, Today): a loader of their own
    /// (VEL-64, VEL-66), so they don't wait behind the first load
    post_wants: Mutex<Sender<Want>>,
    /// MB-1125: what no one is waiting on to draw (a thread's older pages, a thread or side thread read again after an
    /// event): a lane of its own, so a click never queues behind a long thread's history
    fill_wants: Mutex<Sender<Want>>,
    /// MB-1125: the folder this board is kept in on this Mac (disk.rs); None: not kept, or forgotten at sign-out
    disk: Mutex<Option<std::path::PathBuf>>,
    /// MB-1125: threads and side threads (by root) with a read asked for or running, and how many: an event may have
    /// asked for it, so the copy written meanwhile has them read again at launch (disk.rs)
    reads: Mutex<HashMap<String, usize>>,
    /// VEL-176: when a thread's posts or a side thread were first asked for, until they're shown (open_timer.rs)
    asked_at: open_timer::AskedAt,
    /// the channels a screen shows, the first first (`load_first`): their threads come first in the first load
    first: Mutex<Vec<String>>,
    /// the terminals opened from here, by id
    opened: Mutex<HashMap<String, Live>>,
    /// frames for a terminal not known here yet: one just opened whose first frames beat CreateTerminal's answer
    early: Mutex<HashMap<String, Vec<Value>>>,
    /// where terminals' frames go up the stream
    up: Upstream,
    /// this Mac's device key, and how core has it
    key: Mutex<Option<DeviceKey>>,
    device: Mutex<Option<DeviceState>>,
    /// the machine keys the person confirmed here (the Keychain's, read the first time an open needs it)
    trust: Mutex<Option<Arc<MachineTrust>>>,
    /// a machine key waiting for the person to compare, and where their answer goes
    key_check: Mutex<Option<(KeyCheck, Sender<bool>)>>,
    open_problem: Mutex<Option<String>>,
    /// threads' traces, and what their loader is asked for (traces.rs)
    traces: Mutex<traces::Traces>,
    /// posts being written, and the places named for them (drafts.rs)
    drafts: Mutex<drafts::Drafts>,
    trace_asks: Mutex<Sender<traces::Ask>>,
    /// the telemetry board, and what its loader is asked for (telemetry.rs)
    telemetry: Mutex<telemetry::Telemetry>,
    telemetry_asks: Mutex<Sender<telemetry::Ask>>,
    /// what's been done in panes from here, and what came of it (panes.rs)
    inputs: Mutex<panes::Inputs>,
    /// page panes' files asked for from here and their nodes' messages (panes.rs, EXT-220)
    pages: Mutex<panes::Pages>,
    /// the stream ended, or core turned its token down and it waits for another (pointman-client's auth.rs): nothing
    /// goes up it meanwhile
    stream_gone: AtomicBool,
    /// the stream broke and hasn't heard core since (it's reconnecting): the footer's "live updates unavailable"
    stream_down: AtomicBool,
    /// a board on your Wi-Fi answered with another key than the one it was paired with (MB-1012): signed out until
    /// it's paired again, and never trusted quietly
    key_changed: AtomicBool,
    /// this Mac's node as it says itself (local.rs), while the app is attached to it
    local: Mutex<Option<next_board::machines::LocalFacts>>,
    /// the session with it, once the workspace is known
    local_node: Mutex<Option<local::LocalNode>>,
    /// where writes go to core, in order (writes.rs)
    writer: writes::Writer,
    /// the next want live-loader takes panics (stable_tests.rs: it comes back, keep.rs)
    #[cfg(test)]
    panic_once: AtomicBool,
    /// files' bytes fetched to this Mac (media.rs)
    media: media::Media,
    /// new posts' files, waiting to be fetched before they're opened (ahead.rs)
    ahead: ahead::Ahead,
    /// VEL-189: what the extensions marketplace said (market.rs)
    market: market::Market,
    /// the video panes opened from here, and their pictures (video.rs)
    videos: Mutex<video::Videos>,
    /// the calls this app knows, and this device's call's pane (calls.rs)
    calls: calls::Calls,
    /// dd-chips (VEL-102): secrets' chips in posts, their values in memory while shown (secret_reveal.rs)
    reveals: next_board::secrets::Reveals,
    /// VEL-105 step 5b, dd-termapp: Settings' Open terminals in, and how a terminal app is started (outside.rs)
    outside: outside::Here,
}

impl State {
    /// A thread's or side thread's read answered: one that failed leaves it unsure till one succeeds (`failed_reads`).
    fn read_failed(&mut self, w: &Want, failed: bool) {
        let key = match w {
            Want::Posts(t) => t,
            Want::Side(_, root) => root,
            _ => return,
        };
        if failed {
            self.failed_reads.insert(key.clone());
        } else {
            self.failed_reads.remove(key);
        }
    }
}

impl Shared {
    fn trust(&self) -> Arc<MachineTrust> {
        self.trust.lock().unwrap().get_or_insert_with(|| Arc::new(MachineTrust::keychain())).clone()
    }
}

/// A terminal opened from here: its frames go to its hub, which reads them for whichever view shows it; or, opened in
/// your own terminal app, to the relay that passes them to `pointman attach` there (VEL-105 step 5b, outside.rs).
struct Live {
    incoming: Sender<Value>,
    hub: Option<terminal::Hub>,
    outside: Option<Arc<outside::Link>>,
}

/// What's kept of the frames for terminals not known here yet (one just opened, its answer still on the way).
const MOST_PENDING: usize = 1024;
const MOST_EARLY: usize = 16;

impl Shared {
    fn changed(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn want(&self, w: Want) {
        match w {
            // where a post is (GetPost, for a link) too: a link waits for it, and on the loader it waited behind the
            // first load's other channels, past the link's wait (VEL-95)
            // read again, with what's held still shown meanwhile: the fill lane (a first open comes through `want_once`)
            Want::Posts(_) | Want::Side(..) => {
                self.reading(&w, 1);
                let _ = self.fill_wants.lock().unwrap().send(w);
            }
            Want::Today | Want::Channel(_) | Want::Browse(_) | Want::ProjectChannels(_) | Want::Search(_) | Want::PostThread(_) => {
                let _ = self.post_wants.lock().unwrap().send(w);
            }
            Want::Stop => {
                let _ = self.post_wants.lock().unwrap().send(Want::Stop);
                let _ = self.fill_wants.lock().unwrap().send(Want::Stop);
                let _ = self.wants.lock().unwrap().send(Want::Stop);
            }
            _ => {
                let _ = self.wants.lock().unwrap().send(w);
            }
        }
    }

    /// A thread's or side thread's read asked for (`n` 1) or done (`n` minus how many asks it answered): `reads`.
    fn reading(&self, w: &Want, n: isize) {
        let key = match w {
            Want::Posts(t) => t,
            Want::Side(_, root) => root,
            _ => return,
        };
        let mut reads = self.reads.lock().unwrap();
        let left = reads.get(key).map_or(0, |c| *c as isize) + n;
        if left > 0 {
            reads.insert(key.clone(), left as usize);
        } else {
            reads.remove(key);
        }
    }

    /// Asks once while it's pending: the cache says what's been asked for and not yet loaded.
    fn want_once(&self, w: Want) {
        if self.state.lock().unwrap().asked.insert(w.clone()) {
            open_timer::asked(self, &w);
            match w {
                // a screen waits on it: the open lane, never behind a fill (MB-1125)
                Want::Posts(_) | Want::Side(..) | Want::OlderPosts(..) => {
                    self.reading(&w, 1);
                    let _ = self.post_wants.lock().unwrap().send(w);
                }
                w => self.want(w),
            }
        }
    }
}

pub struct LiveBoard {
    shared: Arc<Shared>,
    client: Client,
    /// the board's address, as it was opened (`web_url` puts core's paths on it); "" from `with_client`
    address: String,
    /// what it may write (VEL-44, board.rs): a write it may not make is refused here, before it changes anything, with
    /// a line saying so; its client is held to the same, on its own
    writes: Writes,
}

fn ws(id: &str) -> Value {
    json!({"id": id})
}

/// MB-1190: RunCommand ran a form's verb but answered no card (a core from before MB-1190 refuses it instead)
pub const FORM_CARD_MISSING: &str = "Core made no card for it, so nothing would show how it went. Try again in a moment.";

/// RunCommand's request: the command's name, the rest of the line, and the thread it was typed in.
fn run_command_request(command: &str, args: &str, thread: Option<&str>) -> Value {
    let mut req = json!({"command": command, "args": args});
    if let Some(t) = thread {
        req["channel"] = ws(t);
    }
    req
}

/// `{"id": …}` for an id (`ch_1`), `{"name": …}` for a name or key (`VEL`).
fn reference(text: &str, prefix: &str) -> Value {
    if text.starts_with(prefix) { json!({"id": text}) } else { json!({"name": text}) }
}

impl LiveBoard {
    /// A board at `server` (`https://…`) with `token`. Returns at once; the data arrives behind it.
    pub fn open(server: &str, token: &str) -> LiveBoard {
        LiveBoard::with_client(Client::new(server, token)).with_address(server)
    }

    /// Its address as it was opened, for `web_url`.
    pub fn with_address(mut self, server: &str) -> LiveBoard {
        self.address = server.trim().trim_end_matches('/').to_string();
        let (s, c, address) = (self.shared.clone(), self.client.clone(), self.address.clone());
        std::thread::Builder::new()
            .name("live-ahead".into())
            .spawn(move || keep::kept(&s, "live-ahead", || ahead::run(&s, &c, &address)))
            .unwrap();
        self
    }

    pub fn with_client(client: Client) -> LiveBoard {
        LiveBoard::kept_in(client, None)
    }

    /// MB-1125: with what was kept of it in `disk` shown at once, and the events from where that copy had got to
    /// (disk.rs).
    pub(crate) fn kept_in(client: Client, disk: Option<std::path::PathBuf>) -> LiveBoard {
        iroh_path::registering(&client);
        let mut state = State::default();
        state.event = disk.as_deref().and_then(|d| disk::load(d, &mut state));
        let written = disk::seed(&state);
        let (tx, rx) = channel();
        let (post_tx, post_rx) = channel();
        let (fill_tx, fill_rx) = channel();
        let (events, up) = client.stream(state.event.clone());
        let (trace_tx, trace_rx) = channel();
        let (telemetry_tx, telemetry_rx) = channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            version: AtomicU64::new(1),
            stopped: AtomicBool::new(false),
            load_tries: AtomicU32::new(0),
            wants: Mutex::new(tx),
            post_wants: Mutex::new(post_tx),
            fill_wants: Mutex::new(fill_tx),
            disk: Mutex::new(disk),
            reads: Mutex::default(),
            asked_at: Default::default(),
            first: Mutex::default(),
            opened: Mutex::default(),
            early: Mutex::default(),
            up,
            key: Mutex::new(None),
            device: Mutex::new(None),
            trust: Mutex::new(None),
            key_check: Mutex::new(None),
            open_problem: Mutex::new(None),
            traces: Mutex::default(),
            drafts: Mutex::default(),
            trace_asks: Mutex::new(trace_tx),
            telemetry: Mutex::default(),
            telemetry_asks: Mutex::new(telemetry_tx),
            inputs: Mutex::default(),
            pages: Mutex::default(),
            stream_gone: AtomicBool::new(false),
            stream_down: AtomicBool::new(false),
            key_changed: AtomicBool::new(false),
            local: Mutex::new(None),
            local_node: Mutex::new(None),
            writer: Mutex::new(None),
            media: media::Media::default(),
            ahead: Default::default(),
            market: Default::default(),
            videos: Mutex::default(),
            calls: Default::default(),
            reveals: Default::default(),
            // ---- VEL-105 step 5b, dd-termapp
            outside: Default::default(),
            #[cfg(test)]
            panic_once: AtomicBool::new(false),
        });
        shared.want(Want::Everything);
        // each comes back after a panic (keep.rs)
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new().name("live-loader".into()).spawn(move || keep::kept(&s, "live-loader", || load_loop(&s, &c, &rx, BATCH))).unwrap();
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new()
            .name("live-posts".into())
            .spawn(move || keep::kept(&s, "live-posts", || load_loop(&s, &c, &post_rx, Duration::ZERO)))
            .unwrap();
        if shared.disk.lock().unwrap().is_some() {
            let s = shared.clone();
            std::thread::Builder::new().name("live-disk".into()).spawn(move || disk::writer(&s, written)).unwrap();
        }
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new()
            .name("live-fill".into())
            .spawn(move || keep::kept(&s, "live-fill", || load_loop(&s, &c, &fill_rx, BATCH)))
            .unwrap();
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new()
            .name("live-traces".into())
            .spawn(move || keep::kept(&s, "live-traces", || traces::load_loop(&s, &c, &trace_rx)))
            .unwrap();
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new()
            .name("live-telemetry".into())
            .spawn(move || keep::kept(&s, "live-telemetry", || telemetry::load_loop(&s, &c, &telemetry_rx)))
            .unwrap();
        calls::init(&shared, &client);
        let s = shared.clone();
        std::thread::Builder::new().name("live-events".into()).spawn(move || follow_events(s, events)).unwrap();
        LiveBoard { shared, client, address: String::new(), writes: Writes::All }
    }

    /// At launch: this Mac's device key, made if there's none, and core told its public half once per key and sign-in
    /// (`token`, this board's), as the Mac app does; then whether it's in (`device_state()`). What went wrong stays
    /// there too, for the app to show.
    pub fn register_device(&self, key: DeviceKey, token: &str, mark: std::path::PathBuf) {
        *self.shared.key.lock().unwrap() = Some(key.clone());
        *self.shared.device.lock().unwrap() = Some(DeviceState::Registering);
        let (shared, client, token) = (self.shared.clone(), self.client.clone(), token.to_string());
        std::thread::Builder::new()
            .name("live-device".into())
            .spawn(move || {
                let label = next_device::registration::label();
                match next_device::registration::ensure(&client, &key, &token, &label, &mark) {
                    Ok(_) => shared.want(Want::Device),
                    Err(why) => {
                        eprintln!("pointman-next: this Mac's device key: {why}");
                        *shared.device.lock().unwrap() = Some(DeviceState::Problem(why));
                        shared.changed();
                    }
                }
            })
            .unwrap();
    }

    /// This Mac's node over its local API (MB-730; local.rs), as the Mac app's attachToNode: attached once the
    /// workspace is known (GetMe), signed with this Mac's device key, its state on This Mac's row in `nodes()` at once.
    /// Read-only. Asked again every 15 s while core can't say which workspace.
    pub fn attach_local(&self, key: DeviceKey) {
        let sign: local::Sign = Arc::new(move |p: &str| key.sign(p).map(|s| (s.device, s.signature)).map_err(|e| e.to_string()));
        self.attach_local_with(local::LocalNode::new(sign, Arc::new(|_| {})));
    }

    fn attach_local_with(&self, mut node: local::LocalNode) {
        let weak = Arc::downgrade(&self.shared);
        node.on_change = Arc::new(move |s: Option<local::LocalState>| {
            if let Some(shared) = weak.upgrade() {
                *shared.local.lock().unwrap() = s.map(|s| s.facts());
                shared.changed();
            }
        });
        let (shared, client) = (self.shared.clone(), self.client.clone());
        std::thread::Builder::new()
            .name("live-local".into())
            .spawn(move || {
                while !shared.stopped.load(Ordering::Relaxed) {
                    let me: Result<Value, String> = call(&client, "GetMe", json!({}));
                    if let Some(ws) = me.ok().and_then(|me| me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).map(String::from)) {
                        node.start(&ws);
                        *shared.local_node.lock().unwrap() = Some(node);
                        return;
                    }
                    for _ in 0..150 {
                        if shared.stopped.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .unwrap();
    }

    /// A file as last read (files.rs); None until it's come, asked for then.
    fn file_read(&self, id: &str) -> Option<files::Read> {
        let st = self.shared.state.lock().unwrap();
        match st.files.get(id) {
            Some(r) => Some(r.clone()),
            None => {
                drop(st);
                self.shared.want_once(Want::File(id.to_string()));
                None
            }
        }
    }

    /// Keeps files' bytes in `dir` in place of `~/Library/Application Support/Pointman Next/offline` (tests).
    pub fn with_media_dir(self, dir: std::path::PathBuf) -> LiveBoard {
        self.shared.media.set_dir(dir);
        self
    }

    /// Asks the extensions marketplace at `base` in place of api.pointman.ai (tests).
    pub fn with_market(self, base: &str) -> LiveBoard {
        self.shared.market.set_base(base);
        self
    }

    /// Keeps images' copies at sizes in `dir` in place of `~/Library/Caches/Pointman Next/images` (tests).
    pub fn with_image_dir(self, dir: std::path::PathBuf) -> LiveBoard {
        self.shared.media.copies.set_dir(dir);
        self
    }

    /// Gets its token again from `refresh` when core refuses it (pointman-client's auth.rs): the Keychain's item.
    pub fn with_refresh(self, refresh: pointman_client::Refresh) -> LiveBoard {
        let _ = self.client.clone().with_refresh(refresh);
        self
    }

    /// Holds it to `writes` (VEL-44, board.rs): its own writes refused before they're made, and its client's calls
    /// withheld by the client too. Only tightens.
    pub fn with_writes(mut self, writes: Writes) -> LiveBoard {
        self.writes = pointman_client::stricter(&self.writes, &writes);
        self.client = self.client.clone().with_writes(writes);
        self
    }

    /// The board's lock alone, its client left as it is (tests: each lock holds without the other).
    #[cfg(test)]
    pub(crate) fn with_board_lock_only(mut self, writes: Writes) -> LiveBoard {
        self.writes = writes;
        self
    }

    /// What it may write.
    pub fn writes(&self) -> &Writes {
        &self.writes
    }

    /// None: `what` may be written (in `thread`, when it's in one). Else the line saying it wasn't, also put on the
    /// status line (`take_refused`).
    fn withheld(&self, what: &str, thread: Option<&str>) -> Option<String> {
        let line = match &self.writes {
            Writes::All => return None,
            Writes::Thread(t) if thread == Some(t.as_str()) => return None,
            Writes::Thread(t) => format!("Not sent: Next writes only in {t} ({what})"),
            Writes::None => format!("Not sent: Next is read-only ({what})"),
        };
        self.shared.state.lock().unwrap().refused.push(line.clone());
        self.shared.changed();
        Some(line)
    }

    /// Uses `trust` for the machine keys the person confirms, in place of the Keychain's list (tests).
    pub fn with_trust(self, trust: MachineTrust) -> LiveBoard {
        *self.shared.trust.lock().unwrap() = Some(Arc::new(trust));
        self
    }

    /// Opens a terminal signed by `device` (open::open): its key sealed to the machine's key once the person has
    /// confirmed it (`confirm(machine, fingerprint)`), its frames then by `terminal_stream(id)`. The terminal's id, or
    /// why it didn't open.
    pub fn open_signed(
        &self,
        device: &DeviceKey,
        trust: &MachineTrust,
        confirm: &mut dyn FnMut(&str, &str) -> bool,
        target: &open::Target,
        cols: u16,
        rows: u16,
    ) -> Result<String, String> {
        let me: Value = call(&self.client, "GetMe", json!({}))?;
        let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or("You're in no workspace here.")?;
        let opened = open::open(&self.client, ws, device, trust, confirm, target, cols, rows)?;
        keep_opened(&self.shared, &opened.id, opened.key);
        Ok(opened.id)
    }

    #[cfg(test)]
    fn keep_opened(&self, id: &str, key: Zeroizing<[u8; 32]>) {
        keep_opened(&self.shared, id, key);
    }

    /// Whether the first load is in.
    pub fn loaded(&self) -> bool {
        self.shared.state.lock().unwrap().loaded
    }

    /// The last thing that went wrong (core unreachable, a token refused), until a load works.
    pub fn error(&self) -> Option<String> {
        self.shared.state.lock().unwrap().error.clone()
    }
}

impl Drop for LiveBoard {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        self.shared.want(Want::Stop);
        self.shared.local_node.lock().unwrap().take();
    }
}

/// A terminal just opened from here: its hub, fed the frames that came for it before its answer did.
fn keep_opened(shared: &Shared, id: &str, key: Zeroizing<[u8; 32]>) {
    let (incoming, rx) = channel();
    for f in shared.early.lock().unwrap().remove(id).unwrap_or_default() {
        let _ = incoming.send(f);
    }
    let up = shared.up.clone();
    let send: terminal::Send = Arc::new(move |f: Value| {
        up.send(&f);
    });
    let hub = terminal::Hub::new(id, &key, 0, true, rx, send);
    shared.opened.lock().unwrap().insert(id.to_string(), Live { incoming, hub: Some(hub), outside: None });
}

/// VEL-105 step 5b: a terminal just opened from here for your own terminal app: its relay, fed the frames that came for
/// it before its answer did, the app started on a socket in the temporary folder (outside.rs). Its pane draws again as
/// it opens there, links, ends or can't open (the version goes up).
fn keep_outside(shared: &Arc<Shared>, id: &str, key: Zeroizing<[u8; 32]>, app: next_board::TerminalApp, titled: outside::Titled) {
    let (incoming, rx) = channel();
    for f in shared.early.lock().unwrap().remove(id).unwrap_or_default() {
        let _ = incoming.send(f);
    }
    let up = shared.up.clone();
    let send: terminal::Send = Arc::new(move |f: Value| {
        up.send(&f);
    });
    let launcher = shared.outside.launcher();
    // weak: the relay is kept in `shared` itself
    let board = Arc::downgrade(shared);
    let changed: outside::Changed = Arc::new(move || {
        if let Some(s) = board.upgrade() {
            s.changed();
        }
    });
    let link = outside::Link::start(id, key, true, app, titled, rx, send, changed, launcher, std::env::temp_dir());
    shared.opened.lock().unwrap().insert(id.to_string(), Live { incoming, hub: None, outside: Some(link) });
    // "Opening Ghostty…"
    shared.changed();
}

/// The person compares `fingerprint` with what `machine` shows (`key_check()`), while the open waits; no answer in 10
/// minutes is a no.
fn ask(shared: &Shared, machine: &str, fingerprint: &str) -> bool {
    let (tx, rx) = channel();
    *shared.key_check.lock().unwrap() = Some((KeyCheck { machine: machine.into(), fingerprint: fingerprint.into() }, tx));
    shared.changed();
    let yes = rx.recv_timeout(Duration::from_secs(600)).unwrap_or(false);
    *shared.key_check.lock().unwrap() = None;
    shared.changed();
    yes
}

/// VEL-105 step 5b: what `pointman attach` titles its window with, for a terminal opened like `t` (outside.rs).
fn titled_like(t: &Terminal) -> outside::Titled {
    let session = t.kind == pb::terminal::Kind::KIND_SESSION;
    outside::Titled {
        kind: if session { "session" } else { "shell" },
        machine: if t.machine.name.is_empty() { t.machine.id.clone() } else { t.machine.name.clone() },
        handle: t.agent.as_option().map(|a| a.name.clone()).filter(|n| !n.is_empty()),
    }
}

/// What opening one like `t` opens: the same machine, kind, agent and folder (never its command: one line a shell
/// runs is signed for its own open, and a row doesn't show it).
fn target_like(t: &Terminal) -> open::Target {
    let machine = if t.machine.id.is_empty() { t.machine.name.clone() } else { t.machine.id.clone() };
    let session = t.kind == pb::terminal::Kind::KIND_SESSION;
    open::Target {
        machine,
        kind: if session { open::Kind::Session } else { open::Kind::Shell },
        handle: t.agent.as_option().map(|a| a.name.clone()).filter(|n| !n.is_empty()),
        folder: if session { None } else { t.folder.clone() },
        command: None,
        driver: None,
        pane_ref: None,
    }
}

// ---------------------------------------------------------------- the loader

fn call<T: serde::de::DeserializeOwned>(client: &Client, method: &str, req: Value) -> Result<T, String> {
    call_as(client, method, req).map_err(|e| e.to_string())
}

/// `call`, keeping the client's error: a list's load says whether core refused it or couldn't be reached.
fn call_as<T: serde::de::DeserializeOwned>(client: &Client, method: &str, req: Value) -> Result<T, pointman_client::Error> {
    futures::executor::block_on(client.call::<Value, T>(method, &req))
}

/// A list whose call failed: why in core's words (its refusal's message alone, as Swift's BoardV1.Failure, else what
/// went wrong), and offline when core couldn't be reached at all.
fn failed(e: &pointman_client::Error) -> ListLoad {
    use pointman_client::Error as E;
    let why = match e {
        E::Status { message, .. } if !message.trim().is_empty() => message.clone(),
        e => e.to_string(),
    };
    ListLoad::Failed { why, offline: matches!(e, E::Network(_)) }
}

/// A channel's newest post for its row: `linked.posts[channel.last_post]`, its
/// author in `linked.members` (none without them), the first line of its preview.
/// VEL-226: the members a ListPosts page linked, added to those kept (a page's never drops an earlier one's).
pub(crate) fn keep_linked(shared: &Shared, linked: Option<&pb::Linked>) {
    let Some(l) = linked.filter(|l| !l.members.is_empty()) else { return };
    let mut st = shared.state.lock().unwrap();
    st.linked_members.extend(l.members.iter().map(|m| (m.id.clone(), m.clone())));
}

fn last_post_of(t: &Thread, linked: &pb::Linked) -> Option<LastPost> {
    let id = &t.last_post.as_option()?.id;
    let p = linked.posts.iter().find(|p| !id.is_empty() && p.id == *id)?;
    let at = p.created_at.as_option()?.seconds;
    let by = p.author.as_option()?;
    let who = linked.members.iter().find(|m| m.id == by.id)?;
    let author_name = if who.name.is_empty() { who.handle.clone() } else { who.name.clone() };
    Some(LastPost { author: who.handle.clone(), author_name, preview: next_board::preview_line(&p.preview), at })
}

/// The first wait before a failed full load is asked for again; it doubles with each failure.
#[cfg(not(test))]
const LOAD_AGAIN: Duration = Duration::from_secs(2);
#[cfg(test)]
const LOAD_AGAIN: Duration = Duration::from_millis(40);
/// The longest wait between those loads.
const LOAD_AGAIN_MOST: Duration = Duration::from_secs(60);

/// VEL-170, MB-1200: a full load that failed is asked for again, after 2 s, 4 s, … up to a minute, until one gets
/// through. Nothing else loads `me` or your groups: a wake only reconnects the stream, which goes on after its last
/// event. A board that never learned who you are draws every decision as someone else's, its options dim and
/// unclickable, until the app is quit (James, thread 1018 [70067]). One that has `me` from this Mac's copy (disk.rs)
/// or from GetMe, but not the rest, shows no groups.
fn load_again(shared: &Arc<Shared>) {
    let n = shared.load_tries.fetch_add(1, Ordering::Relaxed);
    let wait = LOAD_AGAIN.saturating_mul(1 << n.min(10)).min(LOAD_AGAIN_MOST);
    let s = shared.clone();
    let _ = std::thread::Builder::new().name("live-load-again".into()).spawn(move || {
        std::thread::sleep(wait);
        // (not when a load since got through, or failed and has a wait of its own)
        if !s.stopped.load(Ordering::Relaxed) && s.load_tries.load(Ordering::Relaxed) == n + 1 {
            s.want(Want::Everything);
        }
    });
}

/// How long a loader waits for more after a want, so an event storm is one reload. The open lane doesn't: a screen is
/// waiting to draw, and `want_once` already asks once (MB-1125: 150 ms of every open).
const BATCH: Duration = Duration::from_millis(150);

fn load_loop(shared: &Arc<Shared>, client: &Client, rx: &Receiver<Want>, wait: Duration) {
    loop {
        let Ok(first) = rx.recv() else { return };
        // what comes together is done together (an event storm is one reload)
        // (with how many times each was asked: `reads` counts them)
        let mut batch = std::collections::BTreeMap::from([(first, 1)]);
        while let Ok(more) = rx.recv_timeout(wait) {
            *batch.entry(more).or_insert(0) += 1;
        }
        if batch.contains_key(&Want::Stop) || shared.stopped.load(Ordering::Relaxed) {
            return;
        }
        for (want, asks) in batch {
            // (the loader the test's next read goes to: live-loader's)
            #[cfg(test)]
            if std::thread::current().name() == Some("live-loader") && shared.panic_once.swap(false, Ordering::SeqCst) {
                panic!("a loader's panic (test): {want:?}");
            }
            let result = serve(shared, client, &want);
            let failed = result.is_err();
            let mut st = shared.state.lock().unwrap();
            // marked failed before the count drops, under the writer's lock order (state, then reads): never in neither
            st.read_failed(&want, failed);
            warm::read(&mut st, &want, !failed);
            shared.reading(&want, -asks);
            st.asked.remove(&want);
            match result {
                Ok(()) => st.error = None,
                Err(e) => {
                    // (said where a person can find it: the app has nowhere to show it yet)
                    eprintln!("pointman-next: {want:?}: {e}");
                    st.error = Some(e)
                }
            }
            if want == Want::Everything {
                if failed {
                    load_again(shared);
                } else {
                    shared.load_tries.store(0, Ordering::Relaxed);
                }
            }
            drop(st);
            shared.changed();
            // a read landed, a click's among them: the next side thread to read ahead may go (warm.rs)
            warm::step(shared);
        }
    }
}

/// Your terminals open now, from all your devices (ListTerminals).
fn terminals_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got = call_as::<pb::ListTerminalsResponse>(client, "ListTerminals", json!({"page": {"limit": 200}}));
    let mut st = shared.state.lock().unwrap();
    match got {
        Ok(got) => {
            st.terminals = got.terminals;
            st.terminals_load = Some(ListLoad::Loaded);
            Ok(())
        }
        Err(e) => {
            st.terminals_load = Some(failed(&e));
            Err(e.to_string())
        }
    }
}

/// The workspace's nodes (ListNodes): a terminal on a machine none of whose nodes is online is Away, and Open a
/// terminal's machines are theirs.
fn nodes_of(shared: &Shared, client: &Client) -> Result<(), String> {
    match call_as::<pb::ListNodesResponse>(client, "ListNodes", json!({"page": {"limit": 200}})) {
        Ok(got) => {
            let mut st = shared.state.lock().unwrap();
            awake::merge_nodes(&mut st, got.nodes);
            st.nodes_load = Some(ListLoad::Loaded);
            Ok(())
        }
        Err(e) => {
            shared.state.lock().unwrap().nodes_load = Some(failed(&e));
            Err(e.to_string())
        }
    }
}

/// Open a terminal's state from the two lists it's made of: the first that failed, else Loading until both are in.
fn both_loads(terminals: Option<&ListLoad>, nodes: Option<&ListLoad>) -> ListLoad {
    match (terminals, nodes) {
        (Some(f @ ListLoad::Failed { .. }), _) | (_, Some(f @ ListLoad::Failed { .. })) => f.clone(),
        (Some(ListLoad::Loaded), Some(ListLoad::Loaded)) => ListLoad::Loaded,
        _ => ListLoad::Loading,
    }
}

/// Whether core has this Mac's device in: its state in ListDevices, by its fingerprint.
fn device_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let Some(key) = shared.key.lock().unwrap().clone() else { return Ok(()) };
    let fp = key.fingerprint().map_err(|e| e.to_string())?;
    let mine: Value = call(client, "ListDevices", json!({"page": {"limit": 200}}))?;
    let this = mine["devices"].as_array().into_iter().flatten().find(|d| d["fingerprint"].as_str().is_some_and(|f| next_device::trust::same(f, &fp)));
    // left out: false (BoardV1's sharePanes)
    {
        let mut st = shared.state.lock().unwrap();
        st.shares_panes = this.map(|d| d["shares"].as_bool().unwrap_or(false));
        st.this_device = this.and_then(|d| d["id"].as_str()).map(str::to_string);
    }
    let state = match this.and_then(|d| d["state"].as_str()) {
        Some("STATE_ROOT" | "STATE_JOINED") => DeviceState::In,
        Some(_) => DeviceState::Waiting,
        None => DeviceState::Problem(format!("Core doesn't list this Mac's device ({fp}).")),
    };
    *shared.device.lock().unwrap() = Some(state);
    shared.changed();
    Ok(())
}

fn serve(shared: &Shared, client: &Client, want: &Want) -> Result<(), String> {
    match want {
        Want::Everything => {
            // what was here before this load began: read again below (reconnected, it may be stale), where a thread a
            // view asks for meanwhile is read fresh on its own loader already (VEL-66: re-read, 2.6 s of a first load)
            let (were_posts, were_tasks): (Vec<String>, Vec<String>) = {
                let st = shared.state.lock().unwrap();
                // (not those this Mac's copy showed, which the stream keeps: MB-1125)
                (st.posts.keys().filter(|t| !st.cached.contains(*t)).cloned().collect(), st.tasks.keys().cloned().collect())
            };
            // (its answer gives the client the workspace too, so the lists after it don't each ask core for it again)
            let me: pb::GetMeResponse = call(client, "GetMe", json!({}))?;
            {
                let mut st = shared.state.lock().unwrap();
                st.me = if me.me.handle.is_empty() { me.me.name.clone() } else { me.me.handle.clone() };
                st.me_id = me.me.id.clone();
            }
            // who you are is drawn from now (a decision's options open to you), even if the lists below fail: the
            // posts are drawn again only when the board's version moves (VEL-170)
            shared.changed();
            lists(shared, client)?;
            // the sidebar shows its channels now; one core wouldn't give before may be there now
            shared.state.lock().unwrap().channels_gone.clear();
            shared.changed();
            attention(shared, client)?;
            // what a view had asked for before this load
            for t in were_posts {
                let read = posts_of(shared, client, &t);
                shared.state.lock().unwrap().read_failed(&Want::Posts(t), read.is_err());
                read?;
            }
            for p in were_tasks {
                tasks_of(shared, client, &p)?;
            }
            let epics: Vec<String> = shared.state.lock().unwrap().epics.keys().cloned().collect();
            for p in epics {
                task_writes::epics_of(shared, client, &p)?;
            }
            // and the side threads it asked for (one whose root has gone isn't the board's failing)
            let sides: Vec<(String, String)> = {
                let mut st = shared.state.lock().unwrap();
                // (what warming held goes, and is read again under its caps: warm.rs)
                warm::drop_held(&mut st);
                st.sides.iter().filter(|(root, _)| !st.cached.contains(*root)).map(|(root, s)| (s.thread.clone(), root.clone())).collect()
            };
            for (t, root) in sides {
                let read = sides::in_thread(shared, client, &t, &root);
                shared.state.lock().unwrap().read_failed(&Want::Side(t, root.clone()), read.is_err());
                if let Err(e) = read {
                    eprintln!("pointman-next: {root}'s side thread: {e}");
                }
            }
            // VEL-145: who's in the threads read and what's at work in them, as core has it now
            let at_work = at_work::threads(&shared.state.lock().unwrap());
            for t in at_work {
                if let Err(e) = at_work::load(shared, client, &t) {
                    eprintln!("pointman-next: {t}'s present and runs: {e}");
                }
            }
            // and the threads' files it read (a thread that's gone isn't the board's failing either)
            let kept = files::reload(&mut shared.state.lock().unwrap());
            for w in kept {
                if let Err(e) = serve(shared, client, &w) {
                    eprintln!("pointman-next: {w:?}: {e}");
                }
            }
            // terminals, the nodes, the device, Settings' reads and your pins, all at once (VEL-66): none needs another's
            // answer. Terminals and the device are owners' and a device's app's, and a core before pins has none: a
            // refusal in any of them isn't the board's.
            let device = shared.key.lock().unwrap().is_some();
            std::thread::scope(|s| {
                let c = client.clone();
                s.spawn(move || {
                    if let Err(e) = terminals_of(shared, &c) {
                        eprintln!("pointman-next: your terminals: {e}");
                    }
                });
                let c = client.clone();
                s.spawn(move || {
                    if let Err(e) = nodes_of(shared, &c) {
                        eprintln!("pointman-next: the nodes: {e}");
                    }
                });
                if device {
                    let c = client.clone();
                    s.spawn(move || {
                        let _ = device_of(shared, &c);
                    });
                }
                for w in [Want::Groups, Want::Workspace, Want::Secrets, Want::Config, Want::Pins, Want::Follows, Want::Extensions, Want::Layout] {
                    let c = client.clone();
                    s.spawn(move || {
                        if let Err(e) = serve(shared, &c, &w) {
                            eprintln!("pointman-next: {w:?}: {e}");
                        }
                    });
                }
            });
            // the workflows again, once they've been asked for (they have no event of their own, and may have failed)
            if shared.state.lock().unwrap().flows.load.is_some() {
                workflow_writes::again(shared);
            }
            // Today again, once it's been read (reconnected: what changed meanwhile came with no today.updated)
            if shared.state.lock().unwrap().today.is_some() {
                shared.want(Want::Today);
            }
            // projects' channels again when next shown (what changed meanwhile came with no event)
            project_channels::stale(shared);
            {
                let mut st = shared.state.lock().unwrap();
                // everything read again: the copy follows the events from the next (MB-1125)
                (st.loaded, st.regap) = (true, false);
            }
            shared.changed();
            Ok(())
        }
        Want::Terminals => terminals_of(shared, client),
        Want::Nodes => nodes_of(shared, client),
        Want::Device => device_of(shared, client),
        Want::Workspace => settings::workspace_of(shared, client),
        Want::Secrets => settings::secrets_of(shared, client),
        Want::Config => config_writes::config_of(shared, client),
        Want::Pins => pins::pins_of(shared, client),
        Want::Today => today::today_of(shared, client),
        Want::TodoDays => today::todo_days_of(shared, client),
        Want::Todos(d) => today::todos_of(shared, client, d),
        Want::Follows => writes::follows_of(shared, client),
        Want::Layout => layout::read(shared, client),
        Want::PostThread(p) => settings::post_thread_of(shared, client, p),
        Want::Lists => lists(shared, client),
        Want::Channel(c) => channel_of(shared, client, c),
        Want::Groups => sidebar_writes::list(shared, client),
        Want::Browse(q) => sidebar_writes::browse_now(shared, client, q),
        Want::ProjectChannels(p) => project_channels::load(shared, client, p),
        Want::Posts(t) => posts_of(shared, client, t),
        Want::OlderPosts(t, to) => older_of(shared, client, t, to.as_deref()),
        Want::AtWork(t) => at_work::load(shared, client, t),
        Want::Side(t, root) => sides::in_thread(shared, client, t, root),
        Want::SignIns(post) => sign_in_cards::read(shared, client, post),
        Want::Members => create::members_of(shared, client),
        Want::Extensions => mcp_writes::extensions_of(shared, client),
        Want::Workflows => workflow_writes::kept(shared, want, workflow_writes::workflows_of(shared, client)),
        Want::Workflow(n) => workflow_writes::kept(shared, want, workflow_writes::workflow_of(shared, client, n)),
        Want::WorkflowRevision(n, r) => workflow_writes::revision_of(shared, client, n, *r),
        Want::WorkflowSchema => workflow_writes::kept(shared, want, workflow_writes::schema_of(shared, client)),
        Want::WorkflowEvents(n) => workflow_writes::kept(shared, want, workflow_writes::events_of(shared, client, n)),
        Want::Tasks(p) => tasks_of(shared, client, p),
        Want::Task(t) => task_of(shared, client, t),
        Want::Epics(p) => task_writes::epics_of(shared, client, p),
        Want::Initiatives => task_close::initiatives_of(shared, client),
        Want::Run(r) => task_close::run_of(shared, client, r),
        Want::ThreadFiles(t) => files::thread_files_of(shared, client, t),
        Want::File(f) => files::file_of(shared, client, f),
        Want::Search(q) => search::search_of(shared, client, q),
        Want::Profile(h) => profiles::profile_of(shared, client, h),
        Want::TaskPosts(t) => tasks::posts_about(shared, client, t),
        Want::Suggest(p) => post_tasks::suggest_of(shared, client, p),
        Want::Older(h) => profiles::older_of(shared, client, h),
        Want::Agent(h) => profiles::agent_of(shared, client, h),
        Want::Attention => attention(shared, client),
        Want::Read(t) => {
            let _: Value = call(client, "UpdateChannelReadState", json!({"channel": ws(t)}))?;
            recount(shared, client, t)
        }
        Want::ReadThread(channel, root) => {
            let _: Value = call(client, "UpdateThreadReadState", json!({"post": ws(root)}))?;
            recount(shared, client, channel)
        }
        Want::Health => health_fix::health_of(shared, client),
        Want::Stop => Ok(()),
    }
}

/// Channels, projects and panes. The projects' load (`projects_load`) is Failed when ListProjects fails, or when
/// ListChannels before it does (the projects aren't asked for then: with core out of reach they'd say Loading for ever);
/// the projects already here stay.
fn lists(shared: &Shared, client: &Client) -> Result<(), String> {
    let projects_failed = |e: pointman_client::Error| {
        shared.state.lock().unwrap().projects_load = Some(failed(&e));
        e.to_string()
    };
    // the three at once (VEL-66: each is a round trip to the board, and none needs another's answer)
    let (channels, projects, panes) = std::thread::scope(|s| {
        let (c1, c2, c3) = (client.clone(), client.clone(), client.clone());
        let channels = s.spawn(move || channels_of(&c1));
        let projects = s.spawn(move || call_as::<pb::ListProjectsResponse>(&c2, "ListProjects", json!({})));
        let panes = s.spawn(move || call::<pb::ListPanesResponse>(&c3, "ListPanes", json!({"page": {"limit": 100}})).unwrap_or_default());
        (channels.join().unwrap(), projects.join().unwrap(), panes.join().unwrap())
    });
    let (mut channels, last) = channels.map_err(|e| {
        shared.state.lock().unwrap().channels_load = Some(failed(&e));
        projects_failed(e)
    })?;
    let projects = projects.map_err(projects_failed)?;
    channels.sort_by_key(|c| std::cmp::Reverse(c.last_post_at.as_option().map_or(0, |t| t.seconds)));
    let mut st = shared.state.lock().unwrap();
    st.channels = channels;
    st.channels_load = Some(ListLoad::Loaded);
    st.last_posts = last;
    st.projects = projects.projects;
    st.projects_load = Some(ListLoad::Loaded);
    st.panes = panes.panes;
    Ok(())
}

/// Reads sent at once (VEL-66): a real board answers one in about 0.3 s, most of it the network's.
static AT_ONCE: AtomicUsize = AtomicUsize::new(6);

/// The most channels of yours read: ten pages.
const CHANNELS_PAGES: usize = 10;

/// Your channels and DMs, every page (ListChannels), and each one's newest post for its row, from the page's `linked`.
fn channels_of(client: &Client) -> Result<(Vec<Channel>, HashMap<String, LastPost>), pointman_client::Error> {
    let mut all = vec![];
    let mut last: HashMap<String, LastPost> = HashMap::new();
    let mut after: Option<String> = None;
    for _ in 0..CHANNELS_PAGES {
        let mut page = json!({"limit": 200});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let got: pb::ListChannelsResponse = call_as(client, "ListChannels", json!({"page": page}))?;
        if let Some(linked) = got.linked.as_option() {
            last.extend(got.channels.iter().filter_map(|c| last_post_of(c, linked).map(|p| (c.id.clone(), p))));
        }
        all.extend(got.channels);
        match got.page.next.clone().filter(|n| !n.is_empty()) {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    Ok((all, last))
}

/// A channel's unread and @N as core counts them now, after a read (VEL-200): core sends no event when a thread is
/// read, and a channel's read leaves the mentions in its threads unread, so neither count is guessed here.
fn recount(shared: &Shared, client: &Client, channel: &str) -> Result<(), String> {
    let got: pb::GetChannelResponse = call_as(client, "GetChannel", json!({"channel": ws(channel)})).map_err(|e| e.to_string())?;
    let Some(now) = got.channel.into_option() else { return Ok(()) };
    let mut st = shared.state.lock().unwrap();
    let st = &mut *st;
    for c in st.channels.iter_mut().chain(st.extra.values_mut()).filter(|c| c.id == channel) {
        (c.unread, c.mentions) = (now.unread, now.mentions);
    }
    drop(st);
    shared.changed();
    Ok(())
}

/// GetChannel: one that isn't in your list (the Inbox's, a link's). One core doesn't give isn't asked for again until
/// the next full load.
fn channel_of(shared: &Shared, client: &Client, channel: &str) -> Result<(), String> {
    let got: Result<pb::GetChannelResponse, pointman_client::Error> = call_as(client, "GetChannel", json!({"channel": ws(channel)}));
    match got {
        Ok(got) => {
            let mut st = shared.state.lock().unwrap();
            match got.channel.into_option() {
                Some(c) => {
                    st.extra.insert(channel.to_string(), c);
                }
                None => {
                    st.channels_gone.insert(channel.to_string());
                }
            }
            Ok(())
        }
        Err(e) => {
            // (with core out of reach it's asked for again once the board is back)
            if matches!(e, pointman_client::Error::Status { .. }) {
                shared.state.lock().unwrap().channels_gone.insert(channel.to_string());
            }
            Err(e.to_string())
        }
    }
}

/// A thread opened with nothing here yet: its newest posts first, enough to fill a window (VEL-64).
const FIRST_PAGE: i32 = 50;
/// Every page after it, back towards the thread's first post: core's most a page.
const OLDER_PAGE: i32 = 200;
/// The most pages read of one thread (10,000 posts, as sides::list).
const MOST_PAGES: usize = 50;

/// A post id's number (`post_123`), which core's pages are ordered by; 0 for none.
fn number(id: &str) -> u64 {
    id.trim_start_matches("post_").parse().unwrap_or(0)
}

/// MB-1125: older posts of a thread held, put before them: one page (`to` None: scrolled to its top), or pages until
/// the post `to` is held (a link, a search hit, a banner for a post far up). Nothing once its first post is held.
fn older_of(shared: &Shared, client: &Client, thread: &str, to: Option<&str>) -> Result<(), String> {
    for _ in 0..MOST_PAGES {
        let oldest = {
            let st = shared.state.lock().unwrap();
            match st.posts.get(thread).and_then(|ps| ps.first()) {
                Some(p) if !st.complete.contains(thread) => p.id.clone(),
                _ => return Ok(()),
            }
        };
        if to.is_some_and(|to| number(to) >= number(&oldest)) {
            return Ok(());
        }
        let page = json!({"limit": OLDER_PAGE, "after": oldest});
        let got: pb::ListPostsResponse =
            call(client, "ListPosts", json!({"channel": ws(thread), "order": "ORDER_NEWEST", "page": page}))?;
        keep_linked(shared, got.linked.as_option());
        let mut st = shared.state.lock().unwrap();
        let held = st.posts.get(thread).cloned().unwrap_or_default();
        let mut posts: Vec<Post> = got.posts.into_iter().rev().filter(|p| !held.iter().any(|h| h.id == p.id)).collect();
        posts.extend(held.iter().cloned());
        st.posts.insert(thread.to_string(), Arc::new(posts));
        st.activity.entry(thread.to_string()).or_default().extend(got.activity);
        if got.page.next.as_ref().is_none_or(|n| n.is_empty()) {
            st.complete.insert(thread.to_string());
        }
        drop(st);
        shared.changed();
        if to.is_none() {
            return Ok(());
        }
    }
    Ok(())
}

/// A thread's main stream, oldest first, and what's around its posts (VEL-64): its newest page first, then older pages
/// back to its first post. A thread with nothing here yet is shown after its newest page (core takes about 2 s a page
/// on a real board), and the whole stream is read again on the fill lane, so the open lane is free for the next click
/// (MB-1125: a side thread waited 6 s behind ch_1018's eight pages); a thread already here keeps what it shows until the
/// whole stream has come again.
fn posts_of(shared: &Shared, client: &Client, thread: &str) -> Result<(), String> {
    let rest = shared.state.lock().unwrap().filling.contains(thread);
    let read = read_posts(shared, client, thread, rest);
    if rest {
        shared.state.lock().unwrap().filling.remove(thread);
    }
    read
}

fn read_posts(shared: &Shared, client: &Client, thread: &str, rest: bool) -> Result<(), String> {
    let (showing, floor) = {
        let st = shared.state.lock().unwrap();
        // read again only as far back as it's held (MB-1125): older pages come when scrolled to or linked
        (!st.posts.contains_key(thread), st.posts.get(thread).and_then(|ps| ps.first()).map(|p| number(&p.id)))
    };
    let (mut posts, mut activity): (Vec<Post>, Vec<PostActivity>) = (vec![], vec![]);
    let mut after: Option<String> = None;
    let started = std::time::Instant::now();
    let mut calls = 0;
    for n in 0..MOST_PAGES {
        let mut page = json!({"limit": if n == 0 && showing { FIRST_PAGE } else { OLDER_PAGE }});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let got: pb::ListPostsResponse =
            call(client, "ListPosts", json!({"channel": ws(thread), "order": "ORDER_NEWEST", "page": page}))?;
        calls += 1;
        // a page comes newest first: oldest first here, before the newer posts already read
        let mut older = got.posts;
        older.reverse();
        older.append(&mut posts);
        posts = older;
        activity.extend(got.activity);
        if let Some(l) = got.linked.as_option() {
            sign_in_cards::keep(&mut shared.state.lock().unwrap(), l);
        }
        keep_linked(shared, got.linked.as_option());
        let next = got.page.next.clone().filter(|n| !n.is_empty());
        if showing && next.is_some() {
            let mut st = shared.state.lock().unwrap();
            let mut shown = posts.clone();
            posts::overlay(&st, &mut shown);
            st.posts.insert(thread.to_string(), Arc::new(shown));
            st.activity.insert(thread.to_string(), activity.clone());
            st.filling.insert(thread.to_string());
            drop(st);
            shared.changed();
            open_timer::shown(shared, &Want::Posts(thread.to_string()), started, posts.len());
            // the rest on the fill lane: no one is waiting on it to draw
            shared.want(Want::Posts(thread.to_string()));
            return Ok(());
        }
        let deep_enough = floor.is_some_and(|f| posts.first().is_some_and(|p| number(&p.id) <= f));
        match next {
            Some(n) if !deep_enough => after = Some(n),
            Some(_) => break,
            None => {
                shared.state.lock().unwrap().complete.insert(thread.to_string());
                break;
            }
        }
    }
    ahead::posts(shared, &posts);
    let mut st = shared.state.lock().unwrap();
    // what a write still on its way shows, in place of core's answer from before it (posts.rs)
    posts::overlay(&st, &mut posts);
    let count = posts.len();
    st.posts.insert(thread.to_string(), Arc::new(posts));
    st.activity.insert(thread.to_string(), activity);
    drop(st);
    // a thread of one page is shown now; one of several was at its first (said once: the first takes the entry)
    open_timer::shown(shared, &Want::Posts(thread.to_string()), started, count);
    open_timer::read(thread, showing || rest, started, count, calls);
    Ok(())
}

/// A project's open tasks, every page of them (VEL-164: SKILL had 212, and one past the first 200 couldn't be opened).
fn tasks_of(shared: &Shared, client: &Client, project: &str) -> Result<(), String> {
    let mut tasks = vec![];
    let mut after: Option<String> = None;
    for _ in 0..MOST_PAGES {
        let mut page = json!({"limit": 200});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let got: pb::ListTasksResponse = call(client, "ListTasks", json!({"project": reference(project, "project_"), "page": page}))?;
        tasks.extend(got.tasks);
        match got.page.next.clone().filter(|n| !n.is_empty()) {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    shared.state.lock().unwrap().tasks.insert(project.to_string(), tasks);
    Ok(())
}

/// GetTask: one task no held list has (a link's, a search result's: VEL-164), kept as an item event's task is. Its
/// project's list is read first when it isn't held, by the key a link looks under: `keep` only puts a task in a held
/// list, and a closed task, which ListTasks never brings, has no other way in.
fn task_of(shared: &Shared, client: &Client, task: &str) -> Result<(), String> {
    let got: pb::GetTaskResponse = call(client, "GetTask", json!({"task": reference(task, "task_")}))?;
    let Some(t) = got.task.into_option() else { return Ok(()) };
    let unread = {
        let st = shared.state.lock().unwrap();
        tasks::project_of(&st.projects, &t)
            .and_then(|id| st.projects.iter().find(|p| p.id == id).map(|p| p.key.clone()))
            .filter(|key| !key.is_empty() && !st.tasks.contains_key(key))
    };
    if let Some(key) = unread {
        tasks_of(shared, client, &key)?;
    }
    tasks::keep(shared, t);
    Ok(())
}

/// The inbox's and Needs you's threads, in their order, and a thread of theirs the cache hasn't got.
fn attention(shared: &Shared, client: &Client) -> Result<(), String> {
    // both at once, and the threads they name that aren't here AT_ONCE at a time (VEL-66: round trips to the board)
    let (inbox, needs, more) = std::thread::scope(|s| {
        let (c1, c2, c3) = (client.clone(), client.clone(), client.clone());
        let inbox = s.spawn(move || call::<pb::ListInboxResponse>(&c1, "ListInbox", json!({"page": {"limit": 100}})));
        let needs = s.spawn(move || call::<pb::ListNeedsYouResponse>(&c2, "ListNeedsYou", json!({})));
        // Asked of you and Needs you's records beside them (notify.rs)
        let more = s.spawn(move || notify::more(&c3));
        (inbox.join().unwrap(), needs.join().unwrap(), more.join().unwrap())
    });
    let (inbox, needs) = (inbox?, needs?);
    let ids = |posts: Vec<&Post>| -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for p in posts {
            if !p.channel.id.is_empty() && !out.contains(&p.channel.id) {
                out.push(p.channel.id.clone());
            }
        }
        out
    };
    let inbox_ids = ids(inbox.items.iter().filter_map(|i| i.post.as_option()).collect());
    let needs_ids = ids(needs.items.iter().filter_map(|i| i.post.as_option()).collect());
    let missing: Vec<String> = {
        let st = shared.state.lock().unwrap();
        inbox_ids.iter().chain(&needs_ids).filter(|id| find(&st, id).is_none()).cloned().collect()
    };
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..AT_ONCE.load(Ordering::Relaxed).min(missing.len()) {
            let (client, next, missing) = (client.clone(), &next, &missing);
            s.spawn(move || {
                while let Some(id) = missing.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(e) = channel_of(shared, &client, id) {
                        eprintln!("pointman-next: {id}: {e}");
                    }
                }
            });
        }
    });
    let mut st = shared.state.lock().unwrap();
    st.inbox = inbox_ids;
    st.needs_you = needs_ids;
    let told = inbox.items.iter().filter_map(|i| i.post.as_option()).chain(needs.items.iter().filter_map(|i| i.post.as_option()));
    warm::notified(&mut st, told);
    drop(st);
    warm(shared);
    warm::step(shared);
    // item by item, with Asked of you and the records (notify.rs)
    notify::keep(shared, &inbox, &needs, more);
    // VEL-105: the cards asking to act as you, Needs you's too (approvals.rs)
    approvals::load(shared, client);
    Ok(())
}

/// How many threads are kept read before they're opened.
const WARM: usize = 20;

/// What's likely opened next is read before it is (MB-1125): the inbox's channels, Needs you's, then those with
/// something unread, newest first, up to `WARM`; one not held here yet is read on the fill lane, so its click shows
/// it at once, and the stream keeps it from then on. (Held only once its read lands: `cached` is the copy's alone.)
fn warm(shared: &Shared) {
    let cold: Vec<String> = {
        let st = shared.state.lock().unwrap();
        let reads = shared.reads.lock().unwrap();
        let unread = st.channels.iter().filter(|c| c.unread > 0 || c.mentions > 0).map(|c| &c.id);
        let mut hot: Vec<&String> = vec![];
        for id in st.inbox.iter().chain(&st.needs_you).chain(unread) {
            if hot.len() < WARM && !hot.contains(&id) {
                hot.push(id);
            }
        }
        hot.into_iter().filter(|t| !st.posts.contains_key(*t) && !reads.contains_key(*t)).cloned().collect()
    };
    shared.state.lock().unwrap().warm.warmed.extend(cold.iter().cloned());
    for t in cold {
        shared.want(Want::Posts(t));
    }
}

fn find<'a>(st: &'a State, id: &str) -> Option<&'a Thread> {
    st.channels.iter().find(|t| t.id == id).or_else(|| st.extra.get(id))
}

// ---------------------------------------------------------------- the events

fn follow_events(
    shared: Arc<Shared>,
    events: impl futures::Stream<Item = Result<Heard, pointman_client::Error>> + Send + 'static,
) {
    let mut events = Box::pin(events);
    // it comes back after a panic, on the same stream (keep.rs)
    keep::kept(&shared, "live-events", || follow(&shared, &mut events));
    shared.stream_gone.store(true, Ordering::Relaxed);
}

/// The events as they come, until the stream ends or the board stops.
fn follow(
    shared: &Arc<Shared>,
    events: &mut std::pin::Pin<Box<impl futures::Stream<Item = Result<Heard, pointman_client::Error>> + Send + 'static>>,
) {
    let shared = shared.clone();
    while let Some(item) = futures::executor::block_on(events.next()) {
        if shared.stopped.load(Ordering::Relaxed) {
            return;
        }
        if shared.stream_down.swap(stream_down(&item), Ordering::Relaxed) != stream_down(&item) {
            shared.changed();
        }
        // heard from core: signed in again after a refusal, the stream takes frames up again
        if !stream_down(&item) {
            shared.stream_gone.store(false, Ordering::Relaxed);
        }
        match item {
            Ok(Heard::Event(event)) => {
                let id = event.id.clone();
                apply(&shared, event);
                // applied: the copy kept on this Mac has it from here (disk.rs), the reads it asked for aside (`reads`)
                let mut st = shared.state.lock().unwrap();
                if !id.is_empty() && !st.regap {
                    st.event = Some(id);
                }
                // core answers: reading ahead may go on (warm.rs)
                st.warm.down = false;
            }
            Ok(Heard::Frame(frame)) => route(&shared, frame),
            // core welcomed it again after a break (or a sign-in): live now, before any event (stream_down, above)
            // VEL-170, MB-1200: and if the last full load failed, one is asked for now that core answers
            Ok(Heard::Back) => {
                if shared.load_tries.load(Ordering::Relaxed) > 0 {
                    shared.want(Want::Everything);
                }
            }
            // behind, or reconnected: what's cached may be stale
            Err(pointman_client::Error::Gap(_)) => {
                // what this Mac's copy showed is read again with the rest, and the copy follows no event till then (MB-1125)
                {
                    let mut st = shared.state.lock().unwrap();
                    st.cached.clear();
                    (st.event, st.regap) = (None, true);
                }
                open_timer::gap(shared.state.lock().unwrap().posts.len());
                shared.want(Want::Everything);
                drafts::rehold(&shared);
                traces::rehold(&shared);
            }
            // signed out (pointman-client's auth.rs): the stream waits for a token, and goes on with it, no relaunch
            Err(pointman_client::Error::Refused(m)) => {
                shared.state.lock().unwrap().error = Some(m);
                shared.stream_gone.store(true, Ordering::Relaxed);
                shared.changed();
            }
            // another key (MB-1012): the stream has stopped for good, and the app asks to pair again
            Err(pointman_client::Error::KeyChanged(m)) => {
                disk::forget(&shared);
                shared.state.lock().unwrap().error = Some(m);
                shared.key_changed.store(true, Ordering::Relaxed);
                shared.stream_gone.store(true, Ordering::Relaxed);
                shared.changed();
            }
            Err(e) => {
                shared.state.lock().unwrap().error = Some(e.to_string());
                shared.changed();
                shared.want(Want::Lists); // (the next success clears it, and what was missed comes with it)
                drafts::rehold(&shared);
                traces::rehold(&shared); // (it reconnects, and core has forgotten what it held)
            }
        }
    }
    shared.stream_gone.store(true, Ordering::Relaxed);
}

/// Whether the stream is down after `item`: a break says so once (the client reconnects behind it), and anything heard
/// from core after (an event, a frame, a gap on reconnecting) says it's back.
fn stream_down(item: &Result<Heard, pointman_client::Error>) -> bool {
    !matches!(item, Ok(_) | Err(pointman_client::Error::Gap(_)))
}

/// A terminal's frame to the pane showing it, or kept until one does; a frame for a terminal not known here yet is kept a
/// little while (one just opened, its answer still on the way). A pane's answers what was done in it (panes.rs).
fn route(shared: &Shared, frame: Value) {
    if frame.get("pane").is_some() || frame.get("paneCtl").is_some() {
        panes::heard(shared, &frame);
        return;
    }
    if let Some(d) = frame.get("draft") {
        drafts::heard(shared, d);
        return;
    }
    let Some(id) = terminal::frame_terminal(&frame).map(str::to_string) else { return };
    if frame["termCtl"].get("closed").is_some() {
        shared.want(Want::Terminals);
    }
    let mut opened = shared.opened.lock().unwrap();
    let Some(live) = opened.get_mut(&id) else {
        let mut early = shared.early.lock().unwrap();
        if early.len() < MOST_EARLY || early.contains_key(&id) {
            let kept = early.entry(id).or_default();
            if kept.len() < MOST_PENDING {
                kept.push(frame);
            }
        }
        return;
    };
    let _ = live.incoming.send(frame);
}

fn apply(shared: &Shared, event: pb::Event) {
    use pb::event::Payload as P;
    // (Next's own name for a channel: VEL-186)
    let thread = event.channel.as_option().map(|c| c.id.clone()).unwrap_or_default();
    match event.payload {
        // one of your devices changed: this Mac's may have been let in
        Some(P::DeviceUpdated(_)) => {
            shared.want(Want::Device);
            approvals::devices_changed(shared); // VEL-105: the let-in sheet's list again (approvals.rs)
        }
        // VEL-105: a card asking to act as you, new or decided (approvals.rs)
        Some(P::ApprovalCreated(a)) => approvals::heard(shared, a.approval.as_option()),
        Some(P::ApprovalUpdated(a)) => approvals::heard(shared, a.approval.as_option()),
        // your settings changed elsewhere: where web links open, as this device has it now
        Some(P::ConfigUpdated(_)) => shared.want(Want::Config),
        // Today changed (a todo, what's waiting on you, a result): read it again
        Some(P::TodayUpdated(_)) => {
            // the history read again as it's next shown: a tick moves today's counts
            {
                let mut st = shared.state.lock().unwrap();
                st.todo_days = None;
                st.todos.clear();
                st.asked.retain(|w| !matches!(w, Want::TodoDays | Want::Todos(_)));
            }
            shared.want(Want::Today)
        }
        // pinned or unpinned, here or on another device: your pins again (an event's pin has no names for its row)
        Some(P::PinAdded(_) | P::PinRemoved(_)) => shared.want(Want::Pins),
        // a side thread followed or unfollowed, here or on another device
        Some(P::FollowUpdated(f)) => writes::follow_updated(shared, &f),
        // an extension added, changed, removed, granted, installed or signed in to: the list again
        Some(P::ExtensionUpdated(_)) => shared.want(Want::Extensions),
        // a pane of yours controlled from a device, or no longer: this Mac's banner, if it names this Mac (EXT-60)
        Some(P::PaneControlled(c)) => {
            shared.state.lock().unwrap().controlled.take(&c, next_board::unix_now());
            shared.changed();
        }
        // this device's layout, after an agent arranged it or another device that shares it saved (layout.rs)
        Some(P::LayoutUpdated(l)) => layout::updated(shared, l.layout.as_option().and_then(|l| serde_json::to_value(l).ok())),
        // a held trace's run did more, or one started or ended: its newest page again
        Some(P::RunEvents(_)) => traces::heard(shared, Some(thread.as_str()).filter(|t| !t.is_empty())),
        Some(P::RunUpdated(r)) => {
            let of = r.run.as_option().and_then(|run| run.channel.as_option()).map(|t| t.id.clone()).filter(|t| !t.is_empty());
            traces::heard(shared, of.as_deref().or(Some(thread.as_str()).filter(|t| !t.is_empty())));
            // VEL-145: the thread's run rows (at_work.rs)
            if let Some(run) = r.run.into_option() {
                at_work::run(shared, run);
            }
        }
        // a node came or went: its machine's terminals are Away or back
        Some(P::NodeUpdated(n)) => match n.now.into_option() {
            Some(now) => {
                let mut st = shared.state.lock().unwrap();
                let mut fresh = st.nodes.clone();
                match fresh.iter_mut().find(|x| x.id == now.id) {
                    Some(slot) => *slot = now,
                    None => fresh.push(now),
                }
                // a keep-awake change out or waiting stays shown (awake.rs)
                awake::merge_nodes(&mut st, fresh);
                drop(st);
                shared.changed();
            }
            None => shared.want(Want::Nodes),
        },
        // into the main stream, or its side thread, or both (`also_in_channel`): sides.rs
        Some(P::PostCreated(p)) => {
            let p = *p;
            if let Some(post) = p.post.into_option() {
                // its thread's files, and the files it shows, again (files.rs)
                files::post_moved(shared, &thread, Some(&post));
                ahead::posts(shared, [&post]);
                sign_in_cards::read_again(shared, p.activity.as_option());
                sign_in_cards::read_card_again(shared, Some(&post));
                warm::replied(&mut shared.state.lock().unwrap(), &post);
                let id = post.id.clone();
                sides::keep(shared, post, p.activity.into_option());
                drafts::posted(shared, &id);
            }
            shared.changed();
            warm::step(shared);
            // the channels' counts and order, the inbox
            shared.want(Want::Lists);
            shared.want(Want::Attention);
        }
        // in place, wherever it's shown: the main stream, its side thread
        Some(P::PostEdited(p)) => {
            let p = *p;
            files::post_moved(shared, &thread, p.post.as_option());
            sign_in_cards::read_again(shared, p.activity.as_option());
            sign_in_cards::read_card_again(shared, p.post.as_option());
            sides::changed(shared, p.post.into_option(), p.activity.into_option());
            shared.changed();
        }
        Some(P::ReactionChanged(p)) => {
            let p = *p;
            sides::changed(shared, None, p.activity.into_option());
            shared.changed();
        }
        // a thread's line under its first post, as core has it now
        Some(P::ThreadUpdated(t)) => {
            if let Some(line) = t.thread.clone().into_option() {
                let root = line.post.as_option().map(|r| r.id.clone()).unwrap_or_default();
                if !root.is_empty() {
                    let line = Some(line).filter(|l| l.replies > 0);
                    sides::side_updated(shared, &thread, &root, line);
                    shared.changed();
                    // one you follow: its row in Threads
                    if shared.state.lock().unwrap().follows.as_ref().is_some_and(|l| l.iter().any(|r| *r == root)) {
                        shared.want(Want::Follows);
                    }
                }
            }
        }
        Some(P::PostDeleted(p)) => {
            files::post_moved(shared, &thread, None);
            let again = {
                let mut st = shared.state.lock().unwrap();
                let mut again = p.post.as_option().map(|d| sides::holding(&st, &d.id)).unwrap_or_default();
                // gone from here at once, so it's gone from the copy kept on this Mac too (MB-1125)
                if let Some(gone) = p.post.as_option().map(|d| d.id.clone()) {
                    if let Some(posts) = st.posts.get_mut(&thread) {
                        Arc::make_mut(posts).retain(|p| p.id != gone);
                    }
                    for side in st.sides.values_mut().filter(|s| s.posts.iter().any(|p| p.id == gone)) {
                        Arc::make_mut(&mut side.posts).retain(|p| p.id != gone);
                    }
                }
                if !thread.is_empty() && st.posts.contains_key(&thread) {
                    again.push(Want::Posts(thread));
                }
                again
            };
            for w in again {
                shared.want(w);
            }
        }
        // VEL-145: who's in it now, and what's going on in it now (at_work.rs); the status's lists too, as before
        Some(P::ChannelPresent(p)) => at_work::present(shared, &thread, p.present),
        Some(P::ChannelStatus(st)) => {
            at_work::status(shared, &thread, st.status);
            shared.want(Want::Lists);
            shared.want(Want::Attention);
        }
        Some(p @ (P::ChannelCreated(_) | P::ChannelRead(_) | P::ThreadRead(_))) => {
            if matches!(p, P::ChannelCreated(_)) {
                project_channels::stale(shared);
            }
            shared.want(Want::Lists);
            shared.want(Want::Attention);
        }
        // one that isn't in your list is read again when it's held
        Some(P::ChannelUpdated(_) | P::ChannelArchived(_) | P::ChannelRestored(_)) => {
            project_channels::stale(shared);
            if shared.state.lock().unwrap().extra.contains_key(&thread) {
                shared.want(Want::Channel(thread));
            }
            shared.want(Want::Lists);
        }
        // someone joined or left: you, on another device, or someone else (your list says which are yours)
        Some(P::ChannelMembers(_)) => shared.want(Want::Lists),
        // a group of yours changed, here or on another device
        Some(P::GroupUpdated(_)) => shared.want(Want::Groups),
        Some(P::ProjectUpdated(_) | P::ProjectArchived(_)) => shared.want(Want::Lists),
        // dd-tasks (VEL-164): a task made, changed or moved, as it is now, in its project's list (a task made since
        // the list was read couldn't be opened from a link or a search)
        Some(P::ItemCreated(i)) => {
            if let Some(pb::__buffa::oneof::event::item_created::Item::Task(t)) = &i.item {
                tasks::keep(shared, Task::clone(t));
            }
        }
        Some(P::ItemUpdated(i)) => {
            if let Some(pb::__buffa::oneof::event::item_updated::Item::Task(t)) = &i.item {
                tasks::keep(shared, Task::clone(t));
            }
        }
        Some(P::ItemMoved(i)) => {
            if let Some(pb::__buffa::oneof::event::item_moved::Item::Task(t)) = &i.item {
                tasks::keep(shared, Task::clone(t));
            }
        }
        // what waits on you changed: Needs you, Asked of you and the records again, with their names (notify.rs)
        Some(P::NeedsYouChanged(_)) => shared.want(Want::Attention),
        // a call started, changed (live, someone in or out, a mute or a hand) or ended: each carries the Call (calls.rs)
        Some(P::CallStarted(c)) => calls::heard(shared, c.call.into_option()),
        Some(P::CallUpdated(c)) => calls::heard(shared, c.call.into_option()),
        Some(P::CallEnded(c)) => calls::heard(shared, c.call.into_option()),
        // the rest (presence, runs, jobs…) isn't drawn yet
        _ => {}
    }
}

// ---------------------------------------------------------------- the trait

impl Board for LiveBoard {
    /// Goes up with each change to what the methods give: a view draws again when it differs from what it drew.
    fn version(&self) -> u64 {
        self.shared.version.load(Ordering::Relaxed)
    }

    fn loaded(&self) -> bool {
        self.shared.state.lock().unwrap().loaded
    }

    fn me(&self) -> String {
        self.shared.state.lock().unwrap().me.clone()
    }

    fn me_id(&self) -> String {
        self.shared.state.lock().unwrap().me_id.clone()
    }

    fn counts(&self) -> Counts {
        let st = self.shared.state.lock().unwrap();
        let inbox_unread: i32 = st.inbox.iter().filter_map(|id| find(&st, id)).map(|t| t.unread.max(0)).sum();
        Counts {
            today_waiting: st.needs_you.len() as u32,
            needs_you: st.needs_you.len() as u32,
            inbox_unread: inbox_unread as u32,
        }
    }

    fn projects(&self) -> Vec<Project> {
        self.shared.state.lock().unwrap().projects.clone()
    }

    fn channels(&self) -> Vec<Channel> {
        self.shared.state.lock().unwrap().channels.clone()
    }

    fn channels_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().channels_load.clone().unwrap_or(ListLoad::Loading)
    }

    /// One of yours, else one read by itself: asked for the first time (GetChannel), unless core has said it has none.
    fn channel(&self, id: &str) -> Option<Channel> {
        let st = self.shared.state.lock().unwrap();
        if let Some(c) = find(&st, id) {
            return Some(c.clone());
        }
        let one = id.strip_prefix("ch_").is_some_and(|n| n.parse::<u64>().is_ok());
        let ask = one && st.loaded && !st.channels_gone.contains(id);
        drop(st);
        if ask {
            self.shared.want_once(Want::Channel(id.to_string()));
        }
        None
    }

    /// Your groups, as ListGroups gave them (sidebar_writes.rs).
    fn groups(&self) -> Vec<Group> {
        self.shared.state.lock().unwrap().sidebar.groups.clone()
    }

    fn thread_last_post(&self, thread: &str) -> Option<LastPost> {
        self.shared.state.lock().unwrap().last_posts.get(thread).cloned()
    }

    /// Loading until core first answers GetToday; Failed (why, offline) when one fails, Today as it was still shown.
    fn today_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().today_load.clone().unwrap_or(ListLoad::Loading)
    }

    fn projects_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().projects_load.clone().unwrap_or(ListLoad::Loading)
    }

    /// Asked on the posts' loader, as a person waits on it; nothing is asked for words that are only spaces.
    fn search(&mut self, query: &str) {
        if search::sent(query).is_none() {
            return;
        }
        self.shared.state.lock().unwrap().searches.asked(query);
        self.shared.changed();
        self.shared.want(Want::Search(query.to_string()));
    }

    fn search_results(&self, query: &str) -> Option<next_board::SearchResults> {
        self.shared.state.lock().unwrap().searches.results(query)
    }

    fn search_load(&self, query: &str) -> ListLoad {
        self.shared.state.lock().unwrap().searches.load(query)
    }

    /// Loading until GetConfig first answers (a failed read too: what's kept from the last launch stays in use)
    fn config_load(&self) -> ListLoad {
        if self.shared.state.lock().unwrap().config.is_some() { ListLoad::Loaded } else { ListLoad::Loading }
    }

    fn inbox(&self) -> Vec<Thread> {
        let st = self.shared.state.lock().unwrap();
        st.inbox.iter().filter_map(|id| find(&st, id).cloned()).collect()
    }

    fn needs_you(&self) -> Vec<Thread> {
        let st = self.shared.state.lock().unwrap();
        st.needs_you.iter().filter_map(|id| find(&st, id).cloned()).collect()
    }

    fn tasks(&self, project: &str) -> Vec<Task> {
        let st = self.shared.state.lock().unwrap();
        match st.tasks.get(project) {
            Some(t) => t.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::Tasks(project.to_string()));
                vec![]
            }
        }
    }

    /// GetTask once, on the loader (VEL-164): the task joins its project's list when core answers.
    fn want_task(&self, task: &str) {
        self.shared.want_once(Want::Task(task.to_string()));
    }

    fn workflows(&self) -> Vec<next_board::pb::Workflow> {
        let st = self.shared.state.lock().unwrap();
        match &st.flows.list {
            Some(l) => l.clone(),
            None => {
                drop(st);
                workflow_writes::ask(&self.shared, Want::Workflows);
                vec![]
            }
        }
    }

    fn workflows_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().flows.load.clone().unwrap_or(ListLoad::Loading)
    }

    fn reload_workflows(&mut self) {
        workflow_writes::again(&self.shared);
    }

    fn workflow_schema(&self) -> next_board::WorkflowSchema {
        let got = self.shared.state.lock().unwrap().flows.schema.clone();
        got.unwrap_or_else(|| {
            workflow_writes::ask(&self.shared, Want::WorkflowSchema);
            Default::default()
        })
    }

    fn workflow_events(&self, name: &str) -> Vec<next_board::WorkflowEvent> {
        let got = self.shared.state.lock().unwrap().flows.events.get(name).cloned();
        got.unwrap_or_else(|| {
            workflow_writes::ask(&self.shared, Want::WorkflowEvents(name.to_string()));
            vec![]
        })
    }

    fn workflow(&self, name: &str) -> Option<next_board::pb::GetWorkflowResponse> {
        let got = self.shared.state.lock().unwrap().flows.details.get(name).cloned();
        if got.is_none() {
            workflow_writes::ask(&self.shared, Want::Workflow(name.to_string()));
        }
        got
    }

    /// where its nodes sit, as core keeps it for every device: read with its file (`workflow`), so None until then
    fn workflow_layout(&self, name: &str) -> Option<next_board::WorkflowLayout> {
        self.shared.state.lock().unwrap().flows.layouts.get(name).cloned()
    }

    fn switch_workflow(&mut self, name: &str, on: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("switching a workflow", None) {
            return Err(why);
        }
        workflow_writes::switch(&self.shared, &self.client, name, on)
    }

    fn test_workflow(&mut self, name: &str, on: Option<bool>) -> Result<u64, String> {
        if let Some(why) = self.withheld("a workflow's test", None) {
            return Err(why);
        }
        let tried = match on {
            Some(on) => workflow_writes::Tried::Switched(on),
            None => workflow_writes::Tried::Saved,
        };
        Ok(workflow_writes::test(&self.shared, &self.client, name, tried))
    }

    fn tested(&self, ticket: u64) -> Option<Result<next_board::workflow_writes::DryRun, next_board::workflow_writes::Refused>> {
        self.shared.state.lock().unwrap().flows.tests.get((ticket as usize).checked_sub(1)?).cloned().flatten()
    }

    fn delete_workflow(&mut self, name: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("deleting a workflow", None) {
            return Err(why);
        }
        workflow_writes::delete(&self.shared, &self.client, name)
    }

    fn workflow_revision(&self, name: &str, revision: i32) -> Option<next_board::pb::GetWorkflowResponse> {
        if revision < 1 {
            return None;
        }
        let st = self.shared.state.lock().unwrap();
        match st.flows.revisions.get(&(name.to_string(), revision)) {
            Some(got) => got.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::WorkflowRevision(name.to_string(), revision));
                None
            }
        }
    }

    fn test_workflow_text(&mut self, name: &str, text: &str) -> Result<u64, String> {
        if let Some(why) = self.withheld("a workflow's test", None) {
            return Err(why);
        }
        Ok(workflow_writes::test(&self.shared, &self.client, name, workflow_writes::Tried::Typed(text.to_string())))
    }

    fn save_workflow(&mut self, name: &str, text: &str, revision: i32) -> Result<u64, String> {
        if let Some(why) = self.withheld("saving a workflow", None) {
            return Err(why);
        }
        Ok(workflow_writes::save(&self.shared, &self.client, name, text, revision))
    }

    fn reject_workflow(&mut self, name: &str, revision: i32) -> Result<u64, String> {
        if let Some(why) = self.withheld("rejecting a workflow", None) {
            return Err(why);
        }
        Ok(workflow_writes::reject(&self.shared, &self.client, name, revision))
    }

    fn saved(&self, ticket: u64) -> Option<Result<next_board::pb::Workflow, next_board::workflow_writes::Refused>> {
        self.shared.state.lock().unwrap().flows.saves.get((ticket as usize).checked_sub(1)?).cloned().flatten()
    }

    fn epics(&self, project: &str) -> Vec<Epic> {
        let st = self.shared.state.lock().unwrap();
        match st.epics.get(project) {
            Some(e) => e.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::Epics(project.to_string()));
                vec![]
            }
        }
    }

    /// A terminal opened from here (`open_terminal`): its frames, opened in turn under its key, and what's typed sent
    /// sealed and tagged, as a signed terminal's are. Asked for again (its pane made again), it reattaches: the same
    /// terminal, its screen drawn again by the node (terminal::Hub). None for one opened elsewhere, whose key this Mac
    /// doesn't hold.
    fn terminal_stream(&self, id: &str) -> Option<TerminalStream> {
        let opened = self.shared.opened.lock().unwrap();
        let live = opened.get(id)?;
        match (&live.hub, &live.outside) {
            (Some(hub), _) => Some(hub.view()),
            (None, Some(link)) => Some(link.view()),
            (None, None) => None,
        }
    }

    fn terminals(&self) -> Vec<Terminal> {
        self.shared.state.lock().unwrap().terminals.clone()
    }

    fn terminals_load(&self) -> ListLoad {
        let st = self.shared.state.lock().unwrap();
        both_loads(st.terminals_load.as_ref(), st.nodes_load.as_ref())
    }

    /// Retry after a failure says Loading until the answers; otherwise what's here stays while it's read again
    fn reload_terminals(&mut self) {
        let mut guard = self.shared.state.lock().unwrap();
        let st = &mut *guard;
        for load in [&mut st.terminals_load, &mut st.nodes_load] {
            if matches!(load, Some(ListLoad::Failed { .. })) {
                *load = None;
            }
        }
        drop(guard);
        self.shared.want(Want::Terminals);
        self.shared.want(Want::Nodes);
    }

    fn device_state(&self) -> Option<DeviceState> {
        self.shared.device.lock().unwrap().clone()
    }

    fn this_machine(&self) -> Option<String> {
        self.shared.local.lock().unwrap().as_ref().map(|l| l.machine.clone()).filter(|m| !m.is_empty())
    }

    /// core's list, with this Mac's node as it says itself (local.rs)
    fn nodes(&self) -> Vec<Node> {
        let nodes = self.shared.state.lock().unwrap().nodes.clone();
        next_board::machines::with_local(nodes, self.shared.local.lock().unwrap().as_ref())
    }

    fn holds_terminal(&self, id: &str) -> bool {
        self.shared.opened.lock().unwrap().contains_key(id)
    }

    // dd-files
    /// a video pane opened from here: its pictures as its direct path brings them (video.rs)
    fn video_feed(&self, pane: &str) -> Option<Arc<dyn next_board::VideoFeed>> {
        video::feed(&self.shared, pane).map(|f| f as Arc<dyn next_board::VideoFeed>)
    }

    /// Only once this Mac's device is in; then on a thread of its own, since the person may be asked to check the
    /// machine's key first (`key_check()`). The new terminal is listed once core has it, and held here.
    fn open_terminal(&self, like: &Terminal) -> Result<(), String> {
        if let Some(why) = self.withheld("opening a terminal", None) {
            return Err(why);
        }
        if next_board::machine_away(&like.machine, &self.nodes()) {
            return Err(format!("{} is away: it's offline.", like.machine.name));
        }
        match self.device_state() {
            Some(DeviceState::In) => {}
            Some(DeviceState::Problem(why)) => return Err(why),
            _ => return Err(next_board::APPROVE.into()),
        }
        let key = self.shared.key.lock().unwrap().clone().ok_or(next_board::APPROVE)?;
        let target = target_like(like);
        let titled = titled_like(like);
        *self.shared.open_problem.lock().unwrap() = None;
        let (shared, client) = (self.shared.clone(), self.client.clone());
        std::thread::Builder::new()
            .name("live-open".into())
            .spawn(move || {
                let trust = shared.trust();
                let opened = (|| {
                    let me: Value = call(&client, "GetMe", json!({}))?;
                    let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or("You're in no workspace here.")?;
                    open::open(&client, ws, &key, &trust, &mut |m, f| ask(&shared, m, f), &target, 100, 30)
                })();
                match opened {
                    // VEL-105 step 5b: in your own terminal app when Settings picked one that's installed (outside.rs)
                    Ok(o) => {
                        match shared.outside.app() {
                            next_board::TerminalApp::Pointman => keep_opened(&shared, &o.id, o.key),
                            app => keep_outside(&shared, &o.id, o.key, app, titled),
                        }
                        shared.want(Want::Terminals);
                    }
                    Err(why) => *shared.open_problem.lock().unwrap() = Some(why),
                }
                shared.changed();
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn key_check(&self) -> Option<KeyCheck> {
        self.shared.key_check.lock().unwrap().as_ref().map(|(k, _)| k.clone())
    }

    fn answer_key_check(&self, trust: bool) {
        if let Some((_, tx)) = self.shared.key_check.lock().unwrap().take() {
            let _ = tx.send(trust);
        }
    }

    fn open_problem(&self) -> Option<String> {
        self.shared.open_problem.lock().unwrap().clone()
    }

    fn panes(&self) -> Vec<Pane> {
        self.shared.state.lock().unwrap().panes.clone()
    }

    /// Up the stream as the Swift app sends it; the node's answer comes back on it (panes.rs), its content into `panes`.
    fn pane_input(&mut self, pane: &str, input: PaneInput) -> Result<u64, String> {
        if let Some(why) = self.withheld("a pane's input", None) {
            return Err(why);
        }
        panes::send(&self.shared, pane, input)
    }

    fn pane_answer(&self, ticket: u64) -> Option<PaneAnswer> {
        panes::answer(&self.shared, ticket)
    }

    fn page_get(&mut self, pane: &str, path: &str) -> Result<u64, String> {
        panes::page_get(&self.shared, pane, path)
    }

    fn page_file(&mut self, req: u64) -> Option<Result<next_board::PageFile, String>> {
        panes::page_file(&self.shared, req)
    }

    fn page_messages(&mut self, pane: &str) -> Vec<Value> {
        panes::page_messages(&self.shared, pane)
    }

    fn page_path(&self, pane: &str) -> Option<String> {
        panes::page_path(&self.shared, pane)
    }

    /// Up the stream unanswered, as a controlled Mac's pointer goes: a page has no blocks for an answer to change.
    fn page_input(&mut self, pane: &str, input: Value) -> Result<(), String> {
        if let Some(why) = self.withheld("a pane's input", None) {
            return Err(why);
        }
        panes::send_unanswered(&self.shared, pane, input)
    }

    fn post_authors(&self, thread: &str) -> Vec<(String, String)> {
        let st = self.shared.state.lock().unwrap();
        let mut out: Vec<(String, String)> = vec![];
        for p in st.posts.get(thread).map(|p| p.as_slice()).unwrap_or(&[]) {
            if let Some(a) = p.author.as_option() {
                let k = (a.id.clone(), a.name.clone());
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
        out
    }

    fn post_count(&self, thread: &str) -> usize {
        // (the lock let go before posts() takes it again: a match on the guard would hold it through the arms)
        let have = self.shared.state.lock().unwrap().posts.get(thread).map(|p| p.len());
        have.unwrap_or_else(|| self.posts(thread).len())
    }

    fn posts(&self, thread: &str) -> Vec<Post> {
        let mut st = self.shared.state.lock().unwrap();
        let held = st.posts.contains_key(thread);
        warm::shown(&mut st, thread, thread, None, held);
        match st.posts.get(thread) {
            Some(p) => p.to_vec(),
            None => {
                drop(st);
                self.shared.want_once(Want::Posts(thread.to_string()));
                vec![]
            }
        }
    }

    fn drafts(&self, thread: &str, root: Option<&str>) -> Vec<next_board::Draft> {
        drafts::shown(&self.shared, thread, root)
    }

    fn writing(&self) -> bool {
        self.shared.drafts.lock().unwrap().any()
    }

    fn older(&self, thread: &str, to: Option<&str>) -> bool {
        {
            let st = self.shared.state.lock().unwrap();
            let Some(oldest) = st.posts.get(thread).and_then(|ps| ps.first()) else { return false };
            // all here, or a post newer than the oldest held that isn't here (a reply in a side thread, gone)
            if st.complete.contains(thread) || to.is_some_and(|to| number(to) >= number(&oldest.id)) {
                return false;
            }
            // its fill brings the next page: asked again once it's in
            if st.filling.contains(thread) {
                return true;
            }
        }
        self.shared.want_once(Want::OlderPosts(thread.to_string(), to.map(str::to_string)));
        true
    }

    /// Asked for and not all here yet: none, or older pages still coming (VEL-64).
    fn posts_loading(&self, thread: &str) -> bool {
        let st = self.shared.state.lock().unwrap();
        st.asked.contains(&Want::Posts(thread.to_string())) || st.filling.contains(thread)
    }

    fn posts_shared(&self, thread: &str) -> Arc<Vec<Post>> {
        let mut st = self.shared.state.lock().unwrap();
        let held = st.posts.contains_key(thread);
        warm::shown(&mut st, thread, thread, None, held);
        match st.posts.get(thread) {
            Some(p) => p.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::Posts(thread.to_string()));
                Arc::default()
            }
        }
    }

    /// A post's side thread, from what's loaded; the first time, it's loaded (ListPosts with `in_thread`), and meanwhile
    /// it's the root alone when the main stream has it.
    fn side_posts(&self, thread: &str, root: &str) -> Vec<Post> {
        let mut st = self.shared.state.lock().unwrap();
        let held = st.sides.contains_key(root);
        // MB-1125: a root with no replies yet is all its side thread has: an open of it is held, and says so
        let alone = !held && sides::alone(&st, thread, root);
        warm::shown(&mut st, root, thread, Some(root), held || alone);
        if let Some(side) = st.sides.get(root) {
            return side.posts.to_vec();
        }
        let meanwhile: Vec<Post> = st.posts.get(thread).and_then(|ps| ps.iter().find(|p| p.id == root).cloned()).into_iter().collect();
        drop(st);
        let want = Want::Side(thread.to_string(), root.to_string());
        self.shared.want_once(want.clone());
        if alone {
            // (read behind it all the same, for a reply that came meanwhile; its read isn't an open's wait)
            self.shared.asked_at.lock().unwrap().remove(&want);
        }
        meanwhile
    }

    /// ListPosts' activity for the main stream, with the side threads' loaded here (their replies' reactions and refs).
    fn activity(&self, thread: &str) -> Vec<PostActivity> {
        let st = self.shared.state.lock().unwrap();
        let mut out = st.activity.get(thread).cloned().unwrap_or_default();
        for side in st.sides.values().filter(|s| s.thread == thread) {
            for a in &side.activity {
                let id = a.post.as_option().map(|p| p.id.as_str());
                if !out.iter().any(|x| x.post.as_option().map(|p| p.id.as_str()) == id) {
                    out.push(a.clone());
                }
            }
        }
        out
    }

    fn reply(&mut self, thread: &str, text: &str) -> Option<Post> {
        if self.withheld("your reply", Some(thread)).is_some() {
            return None;
        }
        self.send(thread, Outgoing { text: text.into(), ..Default::default() }).ok()
    }

    /// Sends it with the post it answers and the side thread it goes in (CreatePost's reply_to and in_thread), and waits
    /// for core's answer (one round trip): the post as core has it, kept where it belongs (sides::keep). Its files go
    /// up first, on this thread (uploads.rs); the reply box starts them as they're attached, and sends with
    /// `send_uploaded`.
    fn send(&mut self, thread: &str, out: Outgoing) -> Result<Post, SendError> {
        self.send_uploaded(thread, out, &[])
    }

    /// `send`, the files those uploads (uploads.rs): the post names the files they made.
    fn send_uploaded(&mut self, thread: &str, out: Outgoing, tickets: &[u64]) -> Result<Post, SendError> {
        // dd-tasks: a task's first comment makes its thread, then goes there (tasks.rs)
        if let Some(task) = next_board::tasks::task_of(thread) {
            let made = self.discuss_task(task).map_err(SendError)?;
            return self.send_uploaded(&made, out, tickets);
        }
        if let Some(why) = self.withheld("your post", Some(thread)) {
            return Err(SendError(why));
        }
        let blocks = uploads::blocks(self, thread, &out, tickets).map_err(SendError)?;
        // in a post's thread, or in the channel itself: one or the other, as core takes it
        let mut req = json!({"blocks": blocks});
        match &out.in_thread {
            Some(p) => {
                req["inThread"] = ws(p);
                if out.also_in_channel {
                    req["alsoInChannel"] = json!(true);
                }
            }
            None => req["channel"] = ws(thread),
        }
        if let Some(p) = &out.reply_to {
            req["replyTo"] = ws(p);
        }
        let done: Result<pb::CreatePostResponse, String> = call(&self.client, "CreatePost", req);
        let why = match done {
            Ok(r) if r.post.is_set() => {
                let post = r.post.into_option().expect("set");
                uploads::sent(tickets);
                // (its event may have come first: kept once)
                sides::keep(&self.shared, post.clone(), None);
                self.shared.changed();
                self.shared.want(Want::Lists);
                return Ok(post);
            }
            Ok(r) => r.refused.unwrap_or_else(|| "core refused the post".into()),
            Err(e) => e,
        };
        self.shared.state.lock().unwrap().error = Some(why.clone());
        self.shared.changed();
        Err(SendError(why))
    }

    /// Runs a slash command on core (RunCommand) and answers its reply, for you only. Core's refusal comes back as the
    /// error, so the text stays in the box to fix.
    fn run_command(&mut self, command: &str, args: &str, thread: Option<&str>) -> Result<String, next_board::SendError> {
        // a command can do anything (spawn, run a job): never in a thread alone
        if let Some(why) = self.withheld(&format!("/{command}"), None) {
            return Err(next_board::SendError(why));
        }
        let done: Result<pb::RunCommandResponse, String> = call(&self.client, "RunCommand", run_command_request(command, args, thread));
        match done {
            Ok(r) => {
                // a command that posted (or a spawn) shows up through the thread's events; ask again in case it's late
                if r.post.is_set() {
                    if let Some(t) = thread {
                        self.shared.want(Want::Posts(t.to_string()));
                    }
                }
                Ok(r.reply)
            }
            Err(e) => Err(next_board::SendError(e)),
        }
    }

    /// MB-1190: a form's verb, run where it was typed: core's card for it, which the form then passes on. Refused or
    /// offline: core's words, and the line stays in the box.
    fn run_form_command(&mut self, command: &str, args: &str, channel: &str, in_thread: Option<&str>) -> Result<String, next_board::SendError> {
        if let Some(why) = self.withheld(&format!("/{command}"), None) {
            return Err(next_board::SendError(why));
        }
        let mut req = run_command_request(command, args, Some(channel));
        if let Some(root) = in_thread {
            req["inThread"] = json!({"id": root});
        }
        let done: Result<pb::RunCommandResponse, String> = call(&self.client, "RunCommand", req);
        let post = done.map_err(next_board::SendError)?.post.as_option().map(|p| p.id.clone()).filter(|p| !p.is_empty());
        // the card shows up through the thread's events; ask again in case it's late
        self.shared.want(Want::Posts(channel.to_string()));
        post.ok_or_else(|| next_board::SendError(FORM_CARD_MISSING.into()))
    }

    /// MB-1190: CancelCommand on a command's card, on the writer, so the form closes at once; core moves the card (and
    /// says no to anyone but whoever ran it), and a refusal's line waits for the app (`take_refused`).
    fn cancel_command(&mut self, post: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("cancelling a command", None) {
            return Err(why);
        }
        writes::send(&self.shared, &self.client, writes::Job {
            method: "CancelCommand",
            req: json!({"post": {"id": post}}),
            late: None,
            back: Box::new(|_, e| Some(format!("Couldn't cancel it: {}", writes::words(e)))),
            took: Box::new(|_, _| {}),
        });
        Ok(())
    }

    /// Zeroes its counts here at once, and tells core. Needs you keeps it (VEL-160), and so does the Inbox (VEL-197).
    fn read(&mut self, thread: &str) {
        {
            let mut st = self.shared.state.lock().unwrap();
            // its own posts' count only: the mentions in its threads stay until each is read, as core keeps them, and
            // core's count comes back once it's marked (`recount`, VEL-200: @N came back after it was zeroed here)
            for c in st.channels.iter_mut().filter(|c| c.id == thread) {
                c.unread = 0;
            }
            if let Some(c) = st.extra.get_mut(thread) {
                c.unread = 0;
            }
            // VEL-197: it stays in the Inbox, read, as core's ListInbox keeps it: core's next answer says when it leaves,
            // so the row you opened doesn't leave the list under you
            // VEL-160: Needs you stays as core has it: a decision waits until it's answered or Done, not until its
            // thread's read (core's waiting(), Swift's needsYou); a needs_you.changed reads it again
        }
        self.shared.changed();
        // marking it read is a write on core: not while it may not write there, and quietly (nobody asked for it)
        let may = match &self.writes {
            Writes::All => true,
            Writes::Thread(t) => t == thread,
            Writes::None => false,
        };
        if may {
            self.shared.want(Want::Read(thread.to_string()));
        }
    }

    /// Its line's unread here at once, then core, always: a thread not in the lists loaded here (an older one, one
    /// opened from the Inbox or a link) can still hold a mention of you, and its @N cleared only when core heard (VEL-200).
    fn read_thread(&mut self, channel: &str, root: &str) {
        let had = {
            let mut st = self.shared.state.lock().unwrap();
            let st = &mut *st;
            let mut had = false;
            let lists = st.activity.values_mut().chain(st.sides.values_mut().map(|s| &mut s.activity));
            for a in lists.flat_map(|l| l.iter_mut()).filter(|a| a.post.as_option().is_some_and(|p| p.id == root)) {
                if let Some(t) = a.thread.as_option_mut().filter(|t| t.unread > 0) {
                    t.unread = 0;
                    had = true;
                }
            }
            had
        };
        if had {
            self.shared.changed();
        }
        // a write on core: quietly not while it may not write there (nobody asked for it)
        let may = match &self.writes {
            Writes::All => true,
            Writes::Thread(t) => t == channel,
            Writes::None => false,
        };
        if may {
            self.shared.want(Want::ReadThread(channel.to_string(), root.to_string()));
        }
    }

    /// VEL-226: the members a thread's faces and names come from: those posts' pages linked, then the workspace's
    /// (ListMembers, as `members` has it) for one no page linked (an agent watching that hasn't posted).
    fn linked(&self, _thread: &str) -> pb::Linked {
        let all = self.members();
        let st = self.shared.state.lock().unwrap();
        let mut members: Vec<pb::MemberSummary> = all
            .into_iter()
            .filter(|m| !st.linked_members.contains_key(&m.id))
            .map(|m| pb::MemberSummary { id: m.id, kind: m.kind, handle: m.handle, name: m.name, avatar_url: m.avatar_url, harness: m.harness, ..Default::default() })
            .collect();
        members.extend(st.linked_members.values().cloned());
        pb::Linked { members, ..Default::default() }
    }

    /// Read when first asked for (the New Direct Message sheet), then kept.
    fn members(&self) -> Vec<pb::Member> {
        let got = self.shared.state.lock().unwrap().members.clone();
        got.unwrap_or_else(|| {
            self.shared.want_once(Want::Members);
            vec![]
        })
    }

    /// New Channel with a first post: its files up already (or sent now, one that wasn't started), then CreateChannel with
    /// the words and a Files block naming them, as a reply's are named (uploads.rs)
    fn create_channel_with(&mut self, name: &str, topic: Option<&str>, out: &Outgoing, tickets: &[u64]) -> Result<Channel, String> {
        if out.files.is_empty() && out.text.trim().is_empty() {
            return self.create_channel(name, topic);
        }
        if let Some(why) = self.withheld("a new channel", None) {
            return Err(why);
        }
        let blocks = uploads::blocks(self, "", out, tickets)?;
        let made = create::create_channel(&self.shared, &self.client, name, topic, blocks)?;
        uploads::sent(tickets);
        Ok(made)
    }

    fn create_channel(&mut self, name: &str, topic: Option<&str>) -> Result<Channel, String> {
        if let Some(why) = self.withheld("a new channel", None) {
            return Err(why);
        }
        create::create_channel(&self.shared, &self.client, name, topic, json!([]))
    }

    fn open_dm(&mut self, handle: &str) -> Result<Channel, String> {
        if let Some(why) = self.withheld("a new DM", None) {
            return Err(why);
        }
        create::open_dm(&self.shared, &self.client, handle)
    }

    fn refresh(&mut self) {
        self.shared.want(Want::Everything);
        traces::refresh(&self.shared);
        telemetry::refresh(&self.shared);
    }

    fn telemetry(&self, days: i32, group_by: &str) -> Option<pb::Telemetry> {
        telemetry::board(&self.shared, days, group_by)
    }

    fn telemetry_problem(&self, days: i32, group_by: &str) -> Option<String> {
        telemetry::problem(&self.shared, days, group_by)
    }

    fn telemetry_version(&self) -> u64 {
        telemetry::version(&self.shared)
    }

    fn reload_telemetry(&mut self, days: i32, group_by: &str) {
        telemetry::reload(&self.shared, days, group_by)
    }

    fn set_telemetry_layout(&mut self, panels: Vec<pb::PanelPlace>) {
        if self.withheld("the telemetry layout", None).is_some() {
            return;
        }
        telemetry::set_layout(&self.shared, panels)
    }

    fn telemetry_events(&self, events: &str, days: i32) -> Option<Vec<pb::TelemetryEvent>> {
        telemetry::events(&self.shared, events, days)
    }

    fn trace(&self, thread: &str) -> Option<pb::WaterfallView> {
        traces::newest(&self.shared, thread)
    }

    fn trace_before(&self, thread: &str, until_ms: i64) -> next_board::TracePage {
        traces::before(&self.shared, thread, until_ms)
    }

    fn trace_days(&self) -> Option<i32> {
        self.shared.state.lock().unwrap().trace_days
    }

    fn workspace_name(&self) -> Option<String> {
        self.shared.state.lock().unwrap().workspace_name.clone()
    }

    fn set_trace_days(&mut self, days: i32) -> Result<(), String> {
        if let Some(why) = self.withheld("how long traces are kept", None) {
            return Err(why);
        }
        settings::set_trace_days(&self.shared, &self.client, days)
    }

    fn owns_workspace(&self) -> Option<bool> {
        self.shared.state.lock().unwrap().owns_workspace
    }

    fn owner_of_workspace(&self) -> Option<bool> {
        self.shared.state.lock().unwrap().owner_of_workspace
    }

    fn keep_awake(&mut self, machine: &str, edit: next_board::awake::Edit) -> Result<(), String> {
        if let Some(why) = self.withheld("keeping a machine awake", None) {
            return Err(why);
        }
        awake::keep_awake(&self.shared, &self.client, machine, edit)
    }

    fn awake_phase(&self, machine: &str) -> next_board::awake::Phase {
        self.shared.state.lock().unwrap().awake.phases.get(machine).cloned().unwrap_or_default()
    }

    fn pins(&self) -> Option<Vec<next_board::Pin>> {
        self.shared.state.lock().unwrap().pins.clone()
    }

    fn pinned(&self, post: &str) -> Option<bool> {
        self.shared.state.lock().unwrap().pins.as_ref()?.iter().find(|p| p.post == post).map(|p| p.side)
    }

    fn pin_post(&mut self, post: &str, side: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("the pin", self.post_channel(post).as_deref()) {
            return Err(why);
        }
        writes::pin(&self.shared, &self.client, post, side)
    }

    fn unpin_post(&mut self, post: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("the unpin", self.post_channel(post).as_deref()) {
            return Err(why);
        }
        writes::unpin(&self.shared, &self.client, post)
    }

    fn following(&self, root: &str) -> Option<bool> {
        self.shared.state.lock().unwrap().follows.as_ref().map(|l| l.iter().any(|r| r == root))
    }

    fn followed(&self) -> Vec<next_board::followed::Followed> {
        self.shared.state.lock().unwrap().followed.clone().unwrap_or_default()
    }

    fn followed_load(&self) -> ListLoad {
        if self.shared.state.lock().unwrap().followed.is_some() { ListLoad::Loaded } else { ListLoad::Loading }
    }

    fn follow(&mut self, root: &str, on: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("following", self.post_channel(root).as_deref()) {
            return Err(why);
        }
        writes::follow(&self.shared, &self.client, root, on)
    }

    fn react(&mut self, post: &str, emoji: &str) -> Result<bool, String> {
        if let Some(why) = self.withheld("your reaction", self.post_channel(post).as_deref()) {
            return Err(why);
        }
        writes::react(&self.shared, &self.client, post, emoji)
    }

    fn stop_control(&mut self, pane: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("stopping control", None) {
            return Err(why);
        }
        writes::stop(&self.shared, &self.client, pane)
    }

    fn pane_control(&self, pane: &str) -> next_board::PaneControl {
        pane_control::control(&self.shared, pane)
    }

    fn set_pane_control(&mut self, pane: &str, on: bool) -> Result<(), String> {
        // giving the keys back is never held back
        if on && let Some(why) = self.withheld("controlling a Mac", None) {
            return Err(why);
        }
        pane_control::set(&self.shared, &self.client, pane, on)
    }

    fn pane_remote(&mut self, pane: &str, event: next_board::RemoteEvent) -> Result<(), String> {
        pane_control::send(&self.shared, pane, event)
    }

    fn extensions(&self) -> Vec<pb::Extension> {
        self.shared.state.lock().unwrap().extensions.clone().unwrap_or_default()
    }

    fn extensions_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().extensions_load.clone().unwrap_or(ListLoad::Loading)
    }

    /// Retry after a failure with nothing here says Loading until the answer; otherwise the list stays while it's read
    fn reload_extensions(&mut self) {
        let mut st = self.shared.state.lock().unwrap();
        if matches!(st.extensions_load, Some(ListLoad::Failed { .. })) && st.extensions.is_none() {
            st.extensions_load = Some(ListLoad::Loading);
        }
        drop(st);
        self.shared.want(Want::Extensions);
    }

    fn extension_change(&self, id: &str) -> Option<next_board::extensions::Changing> {
        self.shared.state.lock().unwrap().approvals.changing.get(id).cloned()
    }

    fn market(&self, query: &next_board::marketplace::Query) -> next_board::marketplace::Answer {
        market::list(&self.shared, query)
    }

    fn market_more(&mut self, query: &next_board::marketplace::Query) {
        market::more(&self.shared, query);
    }

    fn market_retry(&mut self, query: &next_board::marketplace::Query) {
        market::retry(&self.shared, query);
    }

    fn market_page(&self, path: &str) -> (Option<next_board::marketplace::Detail>, ListLoad) {
        market::detail(&self.shared, path)
    }

    fn market_of(&self, publisher: &str) -> Vec<next_board::marketplace::Card> {
        market::publisher(&self.shared, publisher)
    }

    fn market_icon(&self, url: &str) -> Option<std::path::PathBuf> {
        market::icon(&self.shared, url)
    }

    fn save_mcp_server(&mut self, draft: next_board::McpDraft, adding: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("an MCP server", None) {
            return Err(why);
        }
        mcp_writes::save(&self.shared, &self.client, draft, adding)
    }

    fn remove_mcp_server(&mut self, name: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("removing an MCP server", None) {
            return Err(why);
        }
        mcp_writes::remove(&self.shared, &self.client, name)
    }

    fn delete_file(&mut self, file: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("deleting a file", None) {
            return Err(why);
        }
        file_writes::delete(&self.shared, &self.client, file)
    }

    fn share_file(&mut self, file: &str, version: Option<&str>, channel: &str, text: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("sharing a file", Some(channel)) {
            return Err(why);
        }
        file_writes::share(&self.shared, &self.client, file, version, channel, text)
    }

    fn create_request(&mut self, kind: &str, params: Value) -> Result<(), String> {
        if let Some(why) = self.withheld("asking the Mac", None) {
            return Err(why);
        }
        file_writes::request(&self.shared, &self.client, kind, params)
    }

    fn web_url(&self, url: &str) -> Option<String> {
        next_board::file_writes::absolute(&self.address, url)
    }

    /// The board it was opened on, and live while its stream is up: not broken (reconnecting) nor gone for good.
    fn connection(&self) -> next_board::Connection {
        let live = !self.shared.stream_gone.load(Ordering::Relaxed) && !self.shared.stream_down.load(Ordering::Relaxed);
        next_board::Connection { board: self.address.clone(), live, core_version: None }
    }

    /// Core refused its token and the Keychain had no other (pointman-client's auth.rs, VEL-87).
    fn signed_out(&self) -> bool {
        // VEL-105: or signed out of this Mac in Settings › Account (approvals.rs)
        self.client.signed_out()
            || self.shared.state.lock().unwrap().approvals.signed_out_here
            || self.shared.key_changed.load(Ordering::Relaxed)
    }

    fn sign_outs(&self) -> u64 {
        self.shared.state.lock().unwrap().approvals.sign_outs
    }

    /// The Keychain read again after a pairing: a new token goes on at once (the stream connects, everything reloads).
    fn sign_in_again(&mut self) -> bool {
        // paired again after the key changed: its client trusts the old key, so the new pairing opens at the next launch
        if self.shared.key_changed.load(Ordering::Relaxed) {
            return false;
        }
        let renewed = self.client.refresh_now();
        if renewed {
            self.shared.want(Want::Everything);
        }
        renewed
    }

    fn reconnect(&self) {
        self.client.reconnect();
    }

    /// A channel's files as ListChannelFiles gave them; none until they've come (files.rs). No thread (a Files screen
    /// or file panel made before any thread was open) asks core nothing (VEL-159).
    fn thread_files(&self, thread: &str) -> pb::ListChannelFilesResponse {
        if thread.is_empty() {
            return pb::ListChannelFilesResponse::default();
        }
        let st = self.shared.state.lock().unwrap();
        match st.thread_files.get(thread) {
            Some(got) => got.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::ThreadFiles(thread.to_string()));
                pb::ListChannelFilesResponse::default()
            }
        }
    }

    fn file(&self, id: &str) -> Option<pb::File> {
        self.file_read(id).and_then(|r| r.file)
    }

    fn file_gone(&self, id: &str) -> bool {
        self.shared.state.lock().unwrap().files.get(id).is_some_and(|r| r.file.is_none())
    }

    fn file_again(&self, id: &str) {
        self.shared.want(Want::File(id.to_string()));
    }

    fn notes(&self, file: &str) -> Vec<pb::Note> {
        self.file_read(file).map(|r| r.notes).unwrap_or_default()
    }

    fn file_posts(&self, file: &str) -> Vec<pb::FilePost> {
        self.file_read(file).map(|r| r.posts).unwrap_or_default()
    }

    /// The bytes once they're here; until then one fetch starts behind it (media.rs).
    fn media(&self, rendition: &pb::Rendition) -> Option<std::path::PathBuf> {
        media::media(&self.shared, &self.address, rendition, false)
    }

    /// The server's copy at that size where it makes one, kept in Caches; else the original (media.rs).
    fn media_sized(&self, rendition: &pb::Rendition, max_px: u32) -> Option<std::path::PathBuf> {
        media::media_sized(&self.shared, &self.address, rendition, max_px)
    }

    /// The same, its fetch not held behind the screens' (Save As…).
    fn media_now(&self, rendition: &pb::Rendition) -> Option<std::path::PathBuf> {
        media::media(&self.shared, &self.address, rendition, true)
    }

    fn media_problem(&self, rendition: &pb::Rendition) -> Option<String> {
        self.shared.media.problem(rendition)
    }

    fn media_progress(&self, rendition: &pb::Rendition) -> Option<u64> {
        self.shared.media.progress(rendition)
    }

    /// dd-files (VEL-120): a Retry: its failed fetch's words gone, the next ask fetching at once (media.rs).
    fn media_again(&self, rendition: &pb::Rendition) {
        self.shared.media.forget(rendition)
    }

    fn take_refused(&mut self) -> Vec<String> {
        std::mem::take(&mut self.shared.state.lock().unwrap().refused)
    }

    fn move_task(&mut self, task: &str, state: &str) -> Option<Task> {
        if self.withheld("moving a task", None).is_some() {
            return None;
        }
        task_writes::move_task(&self.shared, &self.client, task, state, false)
    }

    fn undo_move(&mut self, task: &str, back: &str) -> Option<Task> {
        if self.withheld("undoing a move", None).is_some() {
            return None;
        }
        task_writes::move_task(&self.shared, &self.client, task, back, true)
    }

    fn replan(&mut self, item: &str, end: next_board::PlanEnd, day: Option<next_board::Ymd>) -> Result<(), String> {
        if let Some(why) = self.withheld("the plan's dates", None) {
            return Err(why);
        }
        task_writes::replan(&self.shared, &self.client, item, end, day)
    }

    fn secrets(&self) -> Vec<pb::Secret> {
        self.shared.state.lock().unwrap().secrets.clone()
    }

    fn secrets_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().secrets_load.clone().unwrap_or(ListLoad::Loading)
    }

    fn secrets_read_at(&self) -> Option<i64> {
        self.shared.state.lock().unwrap().secrets_at
    }

    /// Retry after a failure says Loading until the answer; otherwise the list here stays while it's read again
    fn reload_secrets(&mut self) {
        let mut st = self.shared.state.lock().unwrap();
        if matches!(st.secrets_load, Some(ListLoad::Failed { .. })) {
            st.secrets_load = Some(ListLoad::Loading);
        }
        drop(st);
        self.shared.want(Want::Secrets);
    }

    fn links_open(&self) -> next_board::LinksOpen {
        self.shared.state.lock().unwrap().links_open
    }

    /// Today as core built it, read when first asked for and again when it changes; None until it's here.
    fn today(&self) -> Option<next_board::today::Today> {
        if let Some(t) = self.shared.state.lock().unwrap().today.clone() {
            return Some(t);
        }
        self.shared.want_once(Want::Today);
        None
    }

    /// VEL-218: up to core on the writer (today.rs); Err at once when Next may not write
    fn today_input(&mut self, section: &str, block: &str, input: next_board::today::TodayInput) -> Result<u64, String> {
        if let Some(why) = self.withheld("a todo", None) {
            return Err(why);
        }
        today::input(&self.shared, &self.client, section, block, input)
    }

    fn today_answer(&self, ticket: u64) -> Option<next_board::today::TodayAnswer> {
        self.shared.state.lock().unwrap().today_answers.get((ticket as usize).checked_sub(1)?).cloned()
    }

    fn todo_days(&self) -> Option<Vec<next_board::today::TodoDay>> {
        if let Some(d) = self.shared.state.lock().unwrap().todo_days.clone() {
            return Some(d);
        }
        self.shared.want_once(Want::TodoDays);
        None
    }

    fn todos(&self, day: &str) -> Option<next_board::today::ListTodosResponse> {
        if let Some(t) = self.shared.state.lock().unwrap().todos.get(day).cloned() {
            return Some(t);
        }
        self.shared.want_once(Want::Todos(day.to_string()));
        None
    }

    fn today_sections(&self) -> Vec<String> {
        self.shared.state.lock().unwrap().today_sections.clone().unwrap_or_else(|| next_board::today_from_config(None))
    }

    fn sidebar_items(&self) -> Vec<String> {
        let st = self.shared.state.lock().unwrap();
        next_board::sidebar_from_config(st.config.as_ref().and_then(|c| c.values.get(next_board::SIDEBAR_KEY)))
    }

    fn terminal_config(&self) -> next_board::TerminalConfig {
        self.shared.state.lock().unwrap().terminal_config.clone()
    }

    fn look_config(&self) -> next_board::LookConfig {
        self.shared.state.lock().unwrap().look_config.clone()
    }

    fn mac_updates(&self) -> bool {
        self.shared.state.lock().unwrap().mac_updates.unwrap_or(true)
    }

    fn your_keys(&self) -> std::collections::HashMap<String, Vec<String>> {
        self.shared.state.lock().unwrap().your_keys.clone()
    }

    fn start_with_keys(&mut self, kept: std::collections::HashMap<String, Vec<String>>) {
        let mut st = self.shared.state.lock().unwrap();
        // core's, once it has said, are newer than any this Mac kept
        if st.config.is_none() {
            st.your_keys = kept;
        }
    }

    fn set_config(&mut self, values: Vec<(String, serde_json::Value)>) -> Result<(), String> {
        if let Some(why) = self.withheld("a setting", None) {
            return Err(why);
        }
        config_writes::set_config(&self.shared, &self.client, values)
    }

    fn config_value(&self, key: &str) -> Option<serde_json::Value> {
        self.shared.state.lock().unwrap().config.as_ref()?.values.get(key).cloned()
    }

    fn controlled(&self) -> next_board::controlled::Controlled {
        self.shared.state.lock().unwrap().controlled.clone()
    }

    fn shares_panes(&self) -> Option<bool> {
        self.shared.state.lock().unwrap().shares_panes
    }

    fn post_channel(&self, post: &str) -> Option<String> {
        {
            let st = self.shared.state.lock().unwrap();
            if let Some((t, _)) = st.posts.iter().find(|(_, ps)| ps.iter().any(|p| p.id == post)) {
                return Some(t.clone());
            }
            if let Some(known) = st.post_threads.get(post) {
                return known.clone();
            }
        }
        self.shared.want_once(Want::PostThread(post.to_string()));
        None
    }

    fn post_own_channel(&self, post: &str) -> Option<String> {
        let st = self.shared.state.lock().unwrap();
        let lists = st.posts.values().chain(st.sides.values().map(|s| &s.posts));
        lists.flat_map(|ps| ps.iter()).find(|p| p.id == post).and_then(next_board::own_channel)
    }

    fn post_in_thread(&self, post: &str) -> Option<String> {
        let st = self.shared.state.lock().unwrap();
        st.post_sides.get(post).cloned().or_else(|| {
            st.posts.iter().flat_map(|(_, ps)| ps.iter()).find(|p| p.id == post).and_then(|p| p.in_thread.as_option().map(|r| r.id.clone()))
        })
    }

    /// GetPost answered, with no thread: gone, or not yours to see
    fn post_gone(&self, post: &str) -> bool {
        matches!(self.shared.state.lock().unwrap().post_threads.get(post), Some(None))
    }

    // dd-panes
    fn take_arranged(&mut self) -> Vec<next_board::arranged::Arranged> {
        layout::take(&self.shared)
    }

    /// Only with every write allowed: the layout is no thread's (its client holds it back too, guard.rs).
    fn arranged_closed(&mut self, spec: &serde_json::Map<String, Value>) {
        if self.writes == Writes::All {
            layout::closed(&self.shared, &self.client, spec);
        }
    }

    /// VEL-103: only with every write allowed, as `arranged_closed` (the layout is no thread's)
    fn save_layout(&mut self, root: Value) -> bool {
        self.writes == Writes::All && layout::save(&self.shared, &self.client, root)
    }

    /// As `open_terminal` opens one, with the agent let type for an hour (agent_shell.rs): once per pane.
    fn open_agent_shell(&mut self, spec: &serde_json::Map<String, Value>) -> Result<(), String> {
        let (target, key) = agent_shell::target(spec, next_board::unix_now())?;
        if let Some(why) = self.withheld("an agent's shell", None) {
            return Err(why);
        }
        match self.device_state() {
            Some(DeviceState::In) => {}
            Some(DeviceState::Problem(why)) => return Err(why),
            _ => return Err(next_board::APPROVE.into()),
        }
        let device = self.shared.key.lock().unwrap().clone().ok_or(next_board::APPROVE)?;
        if !self.shared.state.lock().unwrap().layout.shells.claim(&key) {
            return Ok(());
        }
        *self.shared.open_problem.lock().unwrap() = None;
        let (shared, client) = (self.shared.clone(), self.client.clone());
        std::thread::Builder::new()
            .name("live-agent-shell".into())
            .spawn(move || {
                let trust = shared.trust();
                let opened = (|| {
                    let me: Value = call(&client, "GetMe", json!({}))?;
                    let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or("You're in no workspace here.")?;
                    open::open(&client, ws, &device, &trust, &mut |m, f| ask(&shared, m, f), &target, 100, 30)
                })();
                match opened {
                    Ok(o) => {
                        keep_opened(&shared, &o.id, o.key);
                        shared.state.lock().unwrap().layout.shells.opened(&key, &o.id);
                        shared.want(Want::Terminals);
                    }
                    Err(why) => *shared.open_problem.lock().unwrap() = Some(why),
                }
                shared.changed();
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn panes_agents(&self) -> bool {
        let st = self.shared.state.lock().unwrap();
        next_board::config_writes::Shown::of(&st.config.as_ref().map(|c| c.values.clone()).unwrap_or_default()).panes_agents
    }

    fn agent_shell(&self, spec: &serde_json::Map<String, Value>) -> Option<String> {
        let key = agent_shell::key_of(spec)?;
        self.shared.state.lock().unwrap().layout.shells.terminal(&key)
    }

    /// CreatePane, on the writer (pane_open.rs): an extension's pane belongs to no thread, so only with every write.
    // dd-files: a secret sealed here and stored (vault_write.rs)
    fn store_secret(&mut self, draft: next_board::vault::SecretDraft) -> Result<(), String> {
        if let Some(why) = self.withheld("a secret", draft.thread.as_deref()) {
            return Err(why);
        }
        vault_write::store(&self.shared, &self.client, draft)
    }

    fn take_secret_stored(&mut self) -> Option<next_board::vault::SecretStored> {
        let mut st = self.shared.state.lock().unwrap();
        (!st.secrets_stored.is_empty()).then(|| st.secrets_stored.remove(0))
    }

    // VEL-105 step 4: each window takes only its own store's answer (Settings' New Secret…, the window's secret form)
    fn take_secret_stored_named(&mut self, name: &str) -> Option<next_board::vault::SecretStored> {
        let mut st = self.shared.state.lock().unwrap();
        let at = st.secrets_stored.iter().position(|s| s.name == name)?;
        Some(st.secrets_stored.remove(at))
    }

    // VEL-105 step 5: Share panes with my other devices (UpdateDevice shares, as Swift's sharePanes), shown at once;
    // this device's layout read again once core has it (layout.rs), as Swift reads paneLayout again
    fn share_panes(&mut self, on: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("sharing panes", None) {
            return Err(why);
        }
        let id = {
            let mut st = self.shared.state.lock().unwrap();
            let id = st.this_device.clone().ok_or_else(|| "Core doesn't list this Mac's device yet.".to_string())?;
            if st.shares_panes == Some(on) {
                return Ok(());
            }
            st.shares_panes = Some(on);
            id
        };
        self.shared.changed();
        let req = json!({"device": {"id": id}, "changes": {"shares": on}, "updateMask": "shares"});
        writes::send_work(&self.shared, &self.client, writes::Work::Run {
            run: Box::new(move |s, c| {
                let got: Value = call(c, "UpdateDevice", req)?;
                let _ = layout::read(s, c);
                Ok(got)
            }),
            back: Box::new(move |st, e| {
                if st.shares_panes == Some(on) {
                    st.shares_panes = Some(!on);
                }
                Some(format!("{}: {}", next_board::SHARE_PANES_REFUSED, writes::words(e)))
            }),
            // left out: false (BoardV1's sharePanes)
            took: Box::new(|st, got| st.shares_panes = Some(got["device"]["shares"].as_bool().unwrap_or(false))),
        });
        Ok(())
    }

    // VEL-105 step 5: Settings › Storage measures and clears the images' copies (copies.rs) and the downloads (media.rs)
    fn media_folders(&self) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        Some((self.shared.media.copies.dir(), self.shared.media.dir()))
    }

    fn forget_media(&mut self, _offline: bool) {
        // the downloads are looked for on disk at each ask; only the copies are counted here
        self.shared.media.copies.forget();
        self.shared.changed();
    }

    // VEL-105 step 6: your description (UpdateMe), your profile read again once core has it (profiles.rs)
    fn set_description(&mut self, text: &str) -> Result<(), String> {
        if !next_board::profiles::description_fits(text) {
            return Err(format!("{}: a description is at most {} characters", next_board::profiles::DESCRIPTION_REFUSED, next_board::profiles::DESCRIPTION_LIMIT));
        }
        if let Some(why) = self.withheld("changing your description", None) {
            return Err(why);
        }
        profiles::set_description(&self.shared, &self.client, text);
        Ok(())
    }

    // VEL-105 step 6: Older posts on a profile, a page at a time, one on its way at most (a read)
    fn older_posts(&mut self, handle: &str) -> Result<(), String> {
        self.shared.want_once(Want::Older(handle.trim_start_matches('@').to_string()));
        Ok(())
    }

    // VEL-105 step 6b: an agent's settings, read the first time its profile shows (a read, so held writes don't stop it)
    fn agent_settings(&self, handle: &str) -> Option<next_board::agent_profiles::AgentRead> {
        let h = handle.trim_start_matches('@');
        if let Some(r) = self.shared.state.lock().unwrap().agents_read.get(h) {
            return Some(r.clone());
        }
        self.shared.want_once(Want::Agent(h.to_string()));
        None
    }

    // VEL-105 step 6b: Try Again
    fn reload_agent(&mut self, handle: &str) {
        let h = handle.trim_start_matches('@').to_string();
        {
            let mut st = self.shared.state.lock().unwrap();
            st.agents_read.remove(&h);
            st.asked.remove(&Want::Agent(h.clone()));
        }
        self.shared.want_once(Want::Agent(h));
        self.shared.changed();
    }

    // VEL-105 step 6b: an agent's notes (UpdateAgent), owners and admins
    fn set_agent_notes(&mut self, handle: &str, text: &str) -> Result<(), String> {
        use next_board::agent_profiles::{NOTES_LIMIT, NOTES_REFUSED, notes_fit};
        if !notes_fit(text) {
            return Err(format!("{NOTES_REFUSED}: notes are at most {NOTES_LIMIT} characters"));
        }
        if let Some(why) = self.withheld("changing an agent's notes", None) {
            return Err(why);
        }
        profiles::set_agent_notes(&self.shared, &self.client, handle.trim_start_matches('@'), text);
        Ok(())
    }

    // VEL-105 step 6b: Edit how it runs (UpdateAgent), owners and admins
    fn update_agent(&mut self, handle: &str, changes: &next_board::agent_profiles::AgentChanges) -> Result<(), String> {
        if let Some(why) = self.withheld("changing how an agent runs", None) {
            return Err(why);
        }
        profiles::update_agent(&self.shared, &self.client, handle.trim_start_matches('@'), changes);
        Ok(())
    }

    // VEL-105 step 6b: an extension given to an agent or taken away (Grant/RevokeAgentExtension), owners and admins
    fn grant_extension(&mut self, handle: &str, id: &str, add: bool) -> Result<(), String> {
        if let Some(why) = self.withheld(if add { "giving an agent an extension" } else { "taking an extension from an agent" }, None) {
            return Err(why);
        }
        profiles::grant_extension(&self.shared, &self.client, handle.trim_start_matches('@'), id, add);
        Ok(())
    }

    fn open_pane(&mut self, spec: &serde_json::Map<String, Value>) -> Result<(), String> {
        if let Some(why) = self.withheld("an extension's pane", None) {
            return Err(why);
        }
        // dd-files: a video pane opens with a key of its own, signed by this Mac's device (video.rs)
        let device = match self.device_state() {
            Some(DeviceState::In) => Ok(()),
            Some(DeviceState::Problem(why)) => Err(why),
            _ => Err(next_board::APPROVE.to_string()),
        };
        video::open_pane(&self.shared, &self.client, spec, device)
    }

    // dd-tasks
    /// The task's thread: the one it has, else made now (DiscussTask), unless writes are held (it'd be a new thread).
    fn discuss_task(&mut self, task: &str) -> Result<String, String> {
        if let Some(thread) = tasks::known(&self.shared, task) {
            return Ok(thread);
        }
        if let Some(why) = self.withheld("a task's channel", None) {
            return Err(why);
        }
        tasks::discuss(&self.shared, &self.client, task)
    }
    // dd-notify
    fn inbox_items(&self) -> Option<Vec<next_board::notify::Item>> {
        self.shared.state.lock().unwrap().attention.inbox.clone()
    }

    fn asked_items(&self) -> Vec<next_board::notify::Item> {
        self.shared.state.lock().unwrap().attention.asked.clone()
    }

    fn needs_items(&self) -> Vec<next_board::notify::Item> {
        self.shared.state.lock().unwrap().attention.needs.clone()
    }

    fn need_records(&self) -> Option<Vec<next_board::notify::Record>> {
        self.shared.state.lock().unwrap().attention.records.clone()
    }

    fn clear_needs_you(&mut self, post: &str, dismissed: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("taking it off Needs you", self.post_channel(post).as_deref()) {
            return Err(why);
        }
        notify::clear(&self.shared, &self.client, post, dismissed)
    }

    // dd-files
    /// Its bytes go up at once, on a thread of their own (uploads.rs). Held to writes that don't reach `thread`, it
    /// fails at once, nothing sent, its chip saying why.
    fn start_upload(&mut self, thread: &str, file: &next_board::Attachment) -> Option<u64> {
        let t = uploads::start(&self.shared, &self.client, thread, file);
        Some(t)
    }

    fn upload_state(&self, ticket: u64) -> Option<next_board::UploadState> {
        uploads::state(ticket)
    }

    fn cancel_upload(&mut self, ticket: u64) {
        uploads::cancel(ticket)
    }

    /// CreateNote, then the note in the file's notes here (note_writes.rs).
    fn add_note(&mut self, req: pb::CreateNoteRequest) -> Option<pb::Note> {
        note_writes::add(self, req)
    }

    /// UpdateNote {resolved}, then the note as core has it, here (note_writes.rs).
    fn resolve_note(&mut self, note: &str, resolved: bool) -> Option<pb::Note> {
        note_writes::resolve(self, note, resolved)
    }

    // dd-posts (VEL-83; posts.rs): core's "/" list, answering a decision, your own posts' Edit… and Delete

    /// core's "/" list (ListCommands), kept and read again when it's 30 s old; none before core first answers
    fn commands(&self) -> Vec<next_board::Command> {
        posts::commands(&self.shared, &self.client)
    }

    fn is_mine(&self, post: &Post) -> bool {
        let st = self.shared.state.lock().unwrap();
        next_board::posts::is_mine(post, &st.me, Some(&st.me_id))
    }

    fn answer_refused(&self, post: &str) -> Option<String> {
        self.shared.state.lock().unwrap().asks_refused.get(post).cloned()
    }

    fn answer_ask(&mut self, post: &str, choice: Option<i32>, text: Option<&str>) -> Result<(), String> {
        // a session's question types into its pane, on its machine: it names no thread
        let thread = if posts::is_question(&self.shared, post) { None } else { posts::thread_of(&self.shared, post) };
        if let Some(why) = self.withheld("your answer", thread.as_deref()) {
            return Err(why);
        }
        posts::answer(&self.shared, &self.client, post, choice, text)
    }

    fn edit_post(&mut self, post: &str, text: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("your edit", posts::thread_of(&self.shared, post).as_deref()) {
            return Err(why);
        }
        posts::edit(&self.shared, &self.client, post, text)
    }

    fn delete_post(&mut self, post: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("deleting your post", posts::thread_of(&self.shared, post).as_deref()) {
            return Err(why);
        }
        posts::delete(&self.shared, &self.client, post)
    }


    fn member_profile(&self, handle: &str) -> Option<pb::GetProfileResponse> {
        let st = self.shared.state.lock().unwrap();
        if let Some(p) = st.profiles.get(handle) {
            return Some(p.clone());
        }
        drop(st);
        self.shared.want_once(Want::Profile(handle.to_string()));
        None
    }

    fn task_posts(&self, task: &str) -> Option<Vec<(Post, String)>> {
        let st = self.shared.state.lock().unwrap();
        if let Some(p) = st.task_posts.get(task) {
            return Some(p.clone());
        }
        drop(st);
        self.shared.want_once(Want::TaskPosts(task.to_string()));
        None
    }

    // dd-tasks (VEL-104; thread_writes.rs): a thread's Rename…, Archive and Unarchive, Stop Auto-Sync and Stop the Agent

    fn started_it(&self, t: &Thread) -> bool {
        let st = self.shared.state.lock().unwrap();
        next_board::thread_writes::started_by(t, &st.me, Some(st.me_id.as_str()))
    }

    fn rename_thread(&mut self, thread: &str, title: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("renaming the channel", Some(thread)) {
            return Err(why);
        }
        thread_writes::rename(&self.shared, &self.client, thread, title)
    }

    fn archive_thread(&mut self, thread: &str, archive: bool) -> Result<(), String> {
        if let Some(why) = self.withheld(if archive { "archiving the channel" } else { "unarchiving the channel" }, Some(thread)) {
            return Err(why);
        }
        thread_writes::archive(&self.shared, &self.client, thread, archive)
    }

    fn stop_sync(&mut self, thread: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("stopping its auto-sync", Some(thread)) {
            return Err(why);
        }
        thread_writes::stop_sync(&self.shared, &self.client, thread)
    }

    fn stop_agent(&mut self, thread: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("stopping the agent", Some(thread)) {
            return Err(why);
        }
        // VEL-145: the first run at work here that its rows show, "Stopping…" at once; else as core says now
        if let Some(run) = at_work::kept(&self.shared, thread).runs.iter().find(|r| next_board::at_work::run_running(r)) {
            return at_work::stop_run(&self.shared, &self.client, thread, &run.id);
        }
        thread_writes::stop_agent(&self.shared, &self.client, thread)
    }

    fn stop_run(&mut self, thread: &str, run: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("stopping the agent", Some(thread)) {
            return Err(why);
        }
        at_work::stop_run(&self.shared, &self.client, thread, run)
    }

    // VEL-145: who's in a thread and what's at work in it, read once and kept by the stream (at_work.rs)
    fn status(&self, thread: &str) -> Vec<pb::StatusLine> {
        at_work::kept(&self.shared, thread).status
    }

    fn present(&self, thread: &str) -> Vec<pb::Presence> {
        at_work::kept(&self.shared, thread).present
    }

    fn thread_runs(&self, thread: &str) -> Vec<pb::Run> {
        at_work::kept(&self.shared, thread).runs
    }

    fn clear_record(&mut self, record: &str, version: i64, done: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("taking it off Needs you", None) {
            return Err(why);
        }
        thread_writes::clear_record(&self.shared, &self.client, record, version, done)
    }

    fn find_mention(&mut self, channel: &str) {
        thread_writes::find_mention(&self.shared, &self.client, channel)
    }

    fn take_mention(&mut self, thread: &str) -> Option<next_board::thread_writes::Found> {
        self.shared.state.lock().unwrap().lists.found.remove(thread)
    }
    fn find_alerts(&mut self, channel: &str, mentions: bool) {
        thread_writes::find_alerts(&self.shared, &self.client, channel, mentions)
    }
    fn take_alerts(&mut self, channel: &str) -> Option<next_board::thread_writes::Alerts> {
        self.shared.state.lock().unwrap().lists.alerts.remove(channel)
    }

    fn close_task(&mut self, task: &str, how: next_board::task_close::TaskClose) -> Result<(), String> {
        if let Some(why) = self.withheld("closing the task", None) {
            return Err(why);
        }
        task_close::close(&self.shared, &self.client, task, how)
    }

    fn delete_task(&mut self, task: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("deleting the task", None) {
            return Err(why);
        }
        task_close::delete(&self.shared, &self.client, task)
    }

    fn can_delete_tasks(&self) -> bool {
        self.shared.state.lock().unwrap().owns_workspace.unwrap_or(false)
    }

    fn move_to_project(&mut self, task: &str, project: &str, epic: Option<&str>) -> Result<(), String> {
        if let Some(why) = self.withheld("moving the task", None) {
            return Err(why);
        }
        task_close::move_project(&self.shared, &self.client, task, project, epic)
    }

    fn create_group(&mut self, name: &str) -> Result<Group, String> {
        if let Some(why) = self.withheld("making the group", None) {
            return Err(why);
        }
        sidebar_writes::create_group(&self.shared, &self.client, name)
    }

    fn rename_group(&mut self, group: &str, name: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("renaming the group", None) {
            return Err(why);
        }
        sidebar_writes::rename_group(&self.shared, &self.client, group, name)
    }

    fn fold_group(&mut self, group: &str, folded: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("folding the group", None) {
            return Err(why);
        }
        sidebar_writes::fold_group(&self.shared, &self.client, group, folded)
    }

    fn delete_group(&mut self, group: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("deleting the group", None) {
            return Err(why);
        }
        sidebar_writes::delete_group(&self.shared, &self.client, group)
    }

    fn move_group(&mut self, group: &str, after: Option<&str>) -> Result<(), String> {
        if let Some(why) = self.withheld("moving the group", None) {
            return Err(why);
        }
        sidebar_writes::move_group(&self.shared, &self.client, group, after)
    }

    fn move_channel(&mut self, channel: &str, group: Option<&str>, after: Option<&str>) -> Result<(), String> {
        if let Some(why) = self.withheld("moving the channel", None) {
            return Err(why);
        }
        sidebar_writes::move_channel(&self.shared, &self.client, channel, group, after)
    }

    fn join_channel(&mut self, channel: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("joining the channel", None) {
            return Err(why);
        }
        sidebar_writes::join(&self.shared, &self.client, channel)
    }

    fn leave_channel(&mut self, channel: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("leaving the channel", None) {
            return Err(why);
        }
        sidebar_writes::leave(&self.shared, &self.client, channel)
    }

    fn browse(&mut self, query: &str) {
        sidebar_writes::browse(&self.shared, query);
    }

    fn browsed(&self, query: &str) -> Option<Vec<Channel>> {
        sidebar_writes::browsed(&self.shared, query)
    }

    fn browse_load(&self, query: &str) -> ListLoad {
        sidebar_writes::browse_load(&self.shared, query)
    }

    fn project_channels(&self, project: &str) -> Option<Vec<Channel>> {
        project_channels::get(&self.shared, project)
    }

    fn project_channels_load(&self, project: &str) -> ListLoad {
        project_channels::load_of(&self.shared, project)
    }

    fn rename_channel(&mut self, channel: &str, name: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("renaming the channel", None) {
            return Err(why);
        }
        sidebar_writes::rename(&self.shared, &self.client, channel, name)
    }

    fn archive_channel(&mut self, channel: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("archiving the channel", None) {
            return Err(why);
        }
        sidebar_writes::archive(&self.shared, &self.client, channel)
    }

    fn restore_channel(&mut self, channel: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("restoring the channel", None) {
            return Err(why);
        }
        sidebar_writes::restore(&self.shared, &self.client, channel)
    }

    fn read_channel(&mut self, channel: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("marking the channel read", None) {
            return Err(why);
        }
        sidebar_writes::read(&self.shared, &self.client, channel)
    }

    fn archive_project(&mut self, key: &str, archive: bool) -> Result<(), String> {
        if let Some(why) = self.withheld(if archive { "archiving the project" } else { "restoring the project" }, None) {
            return Err(why);
        }
        task_close::archive_project(&self.shared, &self.client, key, archive)
    }

    fn set_project_auto(&mut self, key: &str, on: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("a project's auto mode", None) {
            return Err(why);
        }
        task_close::set_auto(&self.shared, &self.client, key, on)
    }

    /// dd-tasks (VEL-104): asked for the first time the Roadmap draws, then kept
    fn initiatives(&self) -> Vec<next_board::pb::Initiative> {
        let st = self.shared.state.lock().unwrap();
        match &st.initiatives {
            Some(got) => got.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::Initiatives);
                vec![]
            }
        }
    }

    /// dd-tasks (VEL-104): Loading until the first read, then how the last one went
    fn pins_load(&self) -> ListLoad {
        self.shared.state.lock().unwrap().pins_load.clone().unwrap_or(ListLoad::Loading)
    }

    fn reload_pins(&mut self) {
        self.shared.want(Want::Pins);
    }

    /// dd-tasks (VEL-104): one of the recent runs, else GetRun's answer, asked once
    fn run_place(&self, id: &str) -> Option<Result<next_board::pb::Run, String>> {
        if let Some(r) = self.recent_runs().into_iter().find(|r| r.id == id) {
            return Some(Ok(r));
        }
        let st = self.shared.state.lock().unwrap();
        match st.runs_asked.get(id) {
            Some(got) => Some(got.clone()),
            None => {
                drop(st);
                self.shared.want_once(Want::Run(id.to_string()));
                None
            }
        }
    }

    /// a machine's settings change: never from a client held to one thread (it names no thread)
    fn decide_permission(&mut self, post: &str, approve: bool) -> Result<(), String> {
        if let Some(why) = self.withheld(if approve { "approving it" } else { "declining it" }, None) {
            return Err(why);
        }
        posts::decide(&self.shared, &self.client, post, approve)
    }

    /// this Mac's device key while it's in: what `decide_permission`'s Approve signs with
    fn signs(&self) -> bool {
        posts::signer(&self.shared).is_some()
    }

    // dd-chips (VEL-102): secrets' chips (secret_reveal.rs)
    fn secret_chip(&self, post: &str, name: &str) -> next_board::secrets::Chip {
        self.shared.reveals.chip(post, name)
    }

    /// On a thread of its own, signed by this Mac's device key once it's in: a machine holding it answers, which can
    /// take a moment. The chip says Asking meanwhile, and the board changes when the answer's in.
    fn reveal_secret(&self, post: &str, name: &str) {
        let Some(asked) = self.shared.reveals.ask(post, name) else { return };
        self.shared.changed();
        let refused = |why: String| next_board::secrets::Phase::CantShow(why);
        if let Some(why) = self.withheld("revealing a secret", None) {
            return self.shared.reveals.answer(post, name, asked, Err(refused(why)));
        }
        let Some(key) = posts::signer(&self.shared) else {
            return self.shared.reveals.answer(post, name, asked, Err(refused(secret_reveal::NO_KEY.into())));
        };
        let (shared, client, on, secret) = (self.shared.clone(), self.client.clone(), post.to_string(), name.to_string());
        let spawned = std::thread::Builder::new().name("live-reveal".into()).spawn(move || {
            let got = (|| {
                let me: Value = call_as(&client, "GetMe", json!({})).map_err(secret_reveal::Failure::of)?;
                let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).ok_or_else(|| secret_reveal::Failure::Refused("You're in no workspace here.".into()))?;
                secret_reveal::reveal(&client, ws, &key, &secret)
            })();
            shared.reveals.answer(&on, &secret, asked, got.map_err(secret_reveal::Failure::phase));
            shared.changed();
        });
        if let Err(e) = spawned {
            self.shared.reveals.answer(post, name, asked, Err(next_board::secrets::Phase::Failed(e.to_string())));
        }
    }

    fn hide_secret(&self, post: &str, name: Option<&str>) {
        self.shared.reveals.hide(post, name);
        self.shared.changed();
    }

    fn copy_secret(&self, post: &str, name: &str) -> Option<String> {
        self.shared.reveals.copy(post, name)
    }

    fn secrets_busy(&self) -> bool {
        self.shared.reveals.busy()
    }

    // dd-posts (VEL-101): Link to Task… (post_tasks.rs)
    fn task_suggestions(&self, post: &str) -> Option<Vec<next_board::post_tasks::Suggestion>> {
        if let Some(s) = self.shared.state.lock().unwrap().suggestions.get(post) {
            return Some(s.clone());
        }
        self.shared.want_once(Want::Suggest(post.to_string()));
        None
    }

    fn link_post(&mut self, post: &str, task: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("the task", posts::thread_of(&self.shared, post).as_deref()) {
            return Err(why);
        }
        post_tasks::link(&self.shared, &self.client, post, task, true)
    }

    fn unlink_post(&mut self, post: &str, task: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("the task", posts::thread_of(&self.shared, post).as_deref()) {
            return Err(why);
        }
        post_tasks::link(&self.shared, &self.client, post, task, false)
    }

    // dd-calls (VEL-109; calls.rs): core's calls on the writer, in order, as Swift's CallStore chains them
    fn calls(&self) -> Option<next_board::calls::CallStore> {
        Some(calls::snapshot(&self.shared))
    }

    fn start_call(&mut self, thread: &str, agents: &[String]) -> Result<(), String> {
        if agents.len() > 8 {
            return Err("A call takes at most 8 agents.".into());
        }
        if let Some(why) = self.withheld("a call", Some(thread)) {
            return Err(why);
        }
        calls::start(&self.shared, thread, agents);
        Ok(())
    }

    fn join_call(&mut self, call: &str) -> Result<(), String> {
        let thread = calls::snapshot(&self.shared).call(call).map(|c| next_board::calls::thread_of(c).to_string());
        if let Some(why) = self.withheld("a call", thread.as_deref()) {
            return Err(why);
        }
        calls::join(&self.shared, call);
        Ok(())
    }

    fn leave_call(&mut self) {
        calls::leave(&self.shared)
    }

    fn set_call_muted(&mut self, on: bool) {
        calls::update_me(&self.shared, Some(on), None)
    }

    fn set_call_hand(&mut self, up: bool) {
        calls::update_me(&self.shared, None, Some(up))
    }

    fn invite_to_call(&mut self, agents: &[String], force: bool) -> Result<(), String> {
        calls::invite(&self.shared, agents, force)
    }

    fn show_in_call(&mut self, blocks: Vec<pb::Block>, text: Option<&str>) -> Result<(), String> {
        calls::show(&self.shared, blocks, text)
    }

    fn end_call(&mut self) -> Result<(), String> {
        calls::end(&self.shared)
    }

    fn refresh_thread_call(&mut self, thread: &str) {
        calls::refresh_thread(&self.shared, thread)
    }

    fn load_call(&self, call: &str) {
        calls::load(&self.shared, call)
    }

    fn take_call_open(&mut self) -> Option<String> {
        calls::take_open(&self.shared)
    }

    fn take_call_notice(&mut self) -> Option<String> {
        calls::take_notice(&self.shared)
    }

    fn call_feed(&self, call: &str) -> Option<Arc<dyn next_board::CallFeed>> {
        calls::feed(&self.shared, call)
    }

    fn stop_share(&mut self, share: &str) {
        calls::stop_share(&self.shared, share)
    }

    fn stop_sharing(&mut self) {
        calls::stop_sharing(&self.shared)
    }

    // dd-calls-media (VEL-109; call_share.rs): your screen, a window or the camera, up your call's pane
    fn share_screen(&mut self) -> Result<(), String> {
        call_share::screen(&self.shared, &self.client)
    }

    fn share_camera(&mut self) -> Result<(), String> {
        call_share::camera(&self.shared, &self.client)
    }
    // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
    fn approvals(&self) -> Vec<next_board::approvals::Approval> {
        self.shared.state.lock().unwrap().approvals.kept.shown(approvals::now())
    }

    fn approvals_waiting(&self) -> usize {
        self.shared.state.lock().unwrap().approvals.kept.waiting(approvals::now())
    }

    fn approve_approval(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("approving it", None) {
            return Err(why);
        }
        approvals::approve(&self.shared, &self.client, id)
    }

    fn deny_approval(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("denying it", None) {
            return Err(why);
        }
        approvals::deny(&self.shared, &self.client, id)
    }

    fn dismiss_approval(&mut self, id: &str) {
        self.shared.state.lock().unwrap().approvals.kept.dismiss(id);
        self.shared.changed();
    }

    fn let_in_device(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("letting a device in", None) {
            return Err(why);
        }
        approvals::let_in(&self.shared, &self.client, id)
    }

    fn not_my_device(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("taking a device off your list", None) {
            return Err(why);
        }
        approvals::not_mine(&self.shared, &self.client, id)
    }

    fn reload_devices(&mut self) {
        approvals::reload_devices(&self.shared, &self.client)
    }

    fn devices_loaded(&self) -> bool {
        self.shared.state.lock().unwrap().approvals.devices.is_some()
    }

    fn make_pairing(&mut self) -> Result<(), String> {
        if let Some(why) = self.withheld("making a pairing code", None) {
            return Err(why);
        }
        approvals::make_pairing(&self.shared, &self.client);
        Ok(())
    }

    fn pairing(&self) -> Option<Result<next_board::account::Pairing, String>> {
        self.shared.state.lock().unwrap().approvals.pairing.clone()
    }

    fn remove_device(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("removing a device", None) {
            return Err(why);
        }
        approvals::remove_device(&self.shared, &self.client, id)
    }

    fn sign_out_app(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("signing an app out", None) {
            return Err(why);
        }
        approvals::sign_out_app(&self.shared, &self.client, id)
    }

    fn sign_out_here(&mut self) -> Result<(), String> {
        approvals::sign_out_here(&self.shared, &self.client, &self.address)
    }

    fn set_avatar(&mut self, path: &std::path::Path) -> Result<(), String> {
        if let Some(why) = self.withheld("changing your photo", None) {
            return Err(why);
        }
        approvals::set_avatar(&self.shared, &self.client, path)
    }

    fn remove_avatar(&mut self) -> Result<(), String> {
        if let Some(why) = self.withheld("taking your photo off", None) {
            return Err(why);
        }
        approvals::remove_avatar(&self.shared, &self.client);
        Ok(())
    }

    fn panes_blocked(&self) -> Vec<String> {
        let st = self.shared.state.lock().unwrap();
        next_board::config_writes::Shown::of(&st.config.as_ref().map(|c| c.values.clone()).unwrap_or_default()).panes_blocked
    }

    fn change_extension(&mut self, id: &str, change: next_board::agents_writes::Change) -> Result<(), String> {
        if let Some(why) = self.withheld("changing an extension's machines", None) {
            return Err(why);
        }
        approvals::change_extension(&self.shared, &self.client, id, change);
        Ok(())
    }

    fn install_from_market(&mut self, card: &next_board::marketplace::Card, machines: Option<Vec<String>>, allow_unverified: bool) -> Result<(), String> {
        if let Some(why) = self.withheld("installing an extension", None) {
            return Err(why);
        }
        market::install(&self.shared, &self.client, card, machines, allow_unverified);
        Ok(())
    }

    fn start_sign_in(&mut self, id: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("signing in", None) {
            return Err(why);
        }
        approvals::start_sign_in(&self.shared, &self.client, id);
        Ok(())
    }

    fn sign_in(&self) -> Option<(String, Result<next_board::agents_writes::SignIn, String>)> {
        self.shared.state.lock().unwrap().approvals.sign_in.clone()
    }

    fn start_form_sign_in(&mut self, ext: &str, machine: &str, form: &str, label: &str, start: Option<&str>, post: Option<&str>) -> Result<(), String> {
        if let Some(why) = self.withheld("signing in", None) {
            return Err(why);
        }
        let mut req = json!({"extension": {"id": ext}, "nodes": [{"name": machine}], "form": form, "label": label});
        if let Some(start) = start {
            req["start"] = json!(start);
        }
        // MB-1190: the command's card: core moves it as the sign-in goes
        if let Some(post) = post {
            req["post"] = json!({"id": post});
        }
        approvals::start_form_sign_in(&self.shared, &self.client, req);
        Ok(())
    }

    fn follow_form_sign_in(&mut self, id: &str) {
        approvals::form_sign_in_call(&self.shared, &self.client, "GetSignIn", json!({"signIn": {"id": id}}));
    }

    fn answer_form_sign_in(&mut self, id: &str, code: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("signing in", None) {
            return Err(why);
        }
        approvals::form_sign_in_call(&self.shared, &self.client, "AnswerSignIn", json!({"signIn": {"id": id}, "code": code}));
        Ok(())
    }

    fn form_sign_in(&self) -> Option<Result<next_board::agents_writes::FormSignIn, String>> {
        self.shared.state.lock().unwrap().approvals.form_sign_in.clone()
    }

    fn open_sign_in(&mut self, hash: &str) {
        if let Some(why) = self.withheld("signing in", None) {
            self.shared.state.lock().unwrap().approvals.opening = Some((hash.to_string(), next_board::agents_writes::Opening::Failed(why)));
            return;
        }
        approvals::open_sign_in(&self.shared, &self.client, hash);
    }

    fn opening_sign_in(&self) -> Option<(String, next_board::agents_writes::Opening)> {
        self.shared.state.lock().unwrap().approvals.opening.clone()
    }

    fn sign_in_summary(&self, id: &str) -> Option<pb::SignInSummary> {
        self.shared.state.lock().unwrap().sign_ins.get(id).cloned()
    }

    // you as GetMe last had you (Settings › Account's card), read with your devices
    fn profile(&self) -> Option<next_board::Member> {
        self.shared.state.lock().unwrap().approvals.profile.clone()
    }

    // the apps signed in as you, read with your devices (Settings › Account)
    fn apps(&self) -> Vec<next_board::pb::App> {
        self.shared.state.lock().unwrap().approvals.apps.clone().unwrap_or_default()
    }

    // your devices as the let-in sheet last read them; read again when one changed since
    fn devices(&self) -> Vec<next_board::Device> {
        let (list, stale) = {
            let mut st = self.shared.state.lock().unwrap();
            // the first ask reads them (Needs you's waiting devices and Account's list want them from the start)
            let first = !std::mem::replace(&mut st.approvals.devices_asked, true);
            let stale = std::mem::take(&mut st.approvals.devices_stale) || first;
            (st.approvals.devices.clone().unwrap_or_default(), stale)
        };
        if stale {
            approvals::reload_devices(&self.shared, &self.client);
        }
        list
    }
    // ---- end of step 1
    //
    // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
    // the machines' keys: LiveBoard read none before (Security said "None yet" on every board)
    fn machine_keys(&self) -> Vec<next_board::Machine> {
        security::machine_keys(&self.shared, &self.client)
    }
    fn reload_machine_keys(&mut self) {
        security::read_keys(&self.shared, &self.client)
    }
    fn approve_machine_key(&mut self, machine: &str, fingerprint: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("a machine's key", None) {
            return Err(why);
        }
        security::write(&self.shared, &self.client, next_board::security::Write::Approve { machine: machine.into(), fingerprint: fingerprint.into() })
    }
    fn turn_down_machine_key(&mut self, machine: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("a machine's key", None) {
            return Err(why);
        }
        security::write(&self.shared, &self.client, next_board::security::Write::TurnDown { machine: machine.into() })
    }
    fn vault_item(&self, name: &str) -> Option<Result<pb::Secret, String>> {
        security::vault_item(&self.shared, &self.client, name)
    }
    fn reload_vault_item(&mut self, name: &str) {
        security::read_item(&self.shared, &self.client, name)
    }
    fn remove_vault_access(&mut self, name: &str, handle: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("who can use a secret", None) {
            return Err(why);
        }
        security::write(&self.shared, &self.client, next_board::security::Write::RemoveAccess { name: name.into(), handle: handle.into() })
    }
    fn revoke_secret(&mut self, name: &str) -> Result<(), String> {
        if let Some(why) = self.withheld("revoking a secret", None) {
            return Err(why);
        }
        security::write(&self.shared, &self.client, next_board::security::Write::Revoke { name: name.into() })
    }
    fn take_security_said(&mut self) -> Option<next_board::security::Said> {
        security::take_said(&self.shared)
    }
    fn security_busy(&self) -> bool {
        security::busy(&self.shared)
    }
    // ---- end of step 3
    //
    // ---- VEL-105 step 5b, dd-termapp
    /// what macOS says is installed here, looked at again after 10 s (terminal_apps.rs)
    fn terminal_apps(&self) -> Vec<next_board::TerminalApp> {
        terminal_apps::here()
    }
    fn set_terminal_app(&mut self, picked: &str) {
        *self.shared.outside.picked.lock().unwrap() = picked.to_string();
    }
    fn terminal_outside(&self, id: &str) -> Option<next_board::terminal_apps::Outside> {
        self.shared.opened.lock().unwrap().get(id)?.outside.as_ref().map(|l| l.outside())
    }
    fn bring_outside_forward(&self, id: &str) {
        let link = self.shared.opened.lock().unwrap().get(id).and_then(|l| l.outside.clone());
        if let Some(l) = link {
            l.bring_forward();
        }
    }
    fn close_outside(&self, id: &str) {
        let link = self.shared.opened.lock().unwrap().get(id).and_then(|l| l.outside.clone());
        if let Some(l) = link {
            l.close();
        }
    }
    // ---- end of step 5b
    //
    // ---- VEL-105 step 7, dd-machines: Machines' parts and fixes (health_fix.rs)
    fn health(&self) -> Option<Vec<next_board::pb::Health>> {
        health_fix::parts(&self.shared)
    }
    fn fix_health(&mut self, fixes: Vec<next_board::health_fix::Fix>) -> Result<(), String> {
        if let Some(why) = self.withheld("fixing a machine's part", None) {
            return Err(why);
        }
        health_fix::fix(&self.shared, &self.client, fixes);
        Ok(())
    }
    fn fix_progress(&self) -> HashMap<String, next_board::health_fix::Progress> {
        self.shared.state.lock().unwrap().health.fixes.progress.clone()
    }
    fn take_fix_link(&mut self) -> Option<String> {
        self.shared.state.lock().unwrap().health.fixes.take_link()
    }
    fn check_health(&mut self) -> Result<(), String> {
        if let Some(why) = self.withheld("checking machines' parts", None) {
            return Err(why);
        }
        health_fix::check(&self.shared, &self.client);
        Ok(())
    }
    fn checking_health(&self) -> bool {
        self.shared.state.lock().unwrap().health.fixes.checking
    }
    // ---- end of step 7
}

/// Where the app keeps that core has its device key: in its folder, beside its settings.
const DEVICE_MARK: &str = "device-registered";

/// What the app opens at launch ([`open_from_env`]).
pub struct Launch {
    pub board: next_board::SharedBoard,
    /// for the status line when a test board is set: "Test board: …", which it is or why the fixture's open in its place
    pub status: Option<String>,
    /// how the test board went, for Settings; None: none is set
    pub test_board: Option<test_board::Facts>,
    /// `[board] url` when Next has no token for it yet: the app asks for a pairing link (board.rs, sign_in.rs) and
    /// opens the fixture meanwhile; None: nothing to sign in to
    pub sign_in: Option<String>,
    /// no board set, as on a new Mac: the app opens on Add a Workspace, with nothing behind it (MB-1230)
    pub add: bool,
}

/// The board the app opens. With a test board set (`test_board`, the settings file's `[test_board] url`;
/// test_board.rs): that board, its token, device key and machine keys its own, or the fixture with a line saying why
/// not; POINTMAN_SERVER and POINTMAN_TOKEN aren't read at all, so the real board is never the one opened. Else a live
/// board when it knows a server and a token (`POINTMAN_SERVER` and `POINTMAN_TOKEN`), else as `open_from_settings` ends.
pub fn open_from_env(test_board: Option<&str>) -> Launch {
    open_from(test_board, &test_board::ThisMac)
}

/// The board the app opens, from the settings file. `[board] url` (`board`) comes first: James's own board as the app,
/// signed in with the token Next kept when it was paired (sign_in.rs), under `[board] writes` (`writes`, board.rs);
/// with no token yet, the fixture and `sign_in`, for the app to ask for a pairing link. Unset, as [`open_from_env`]:
/// the test board, else POINTMAN_SERVER and POINTMAN_TOKEN, else the fixture when `POINTMAN_NEXT_FIXTURE` asks for it
/// (`sample`: as it is; next-board's `FixtureMode` has the others), else nothing yet and `add` (MB-1230).
pub fn open_from_settings(board: Option<&str>, writes: Option<&str>, test_board: Option<&str>) -> Launch {
    open_with(board, writes, test_board, &test_board::ThisMac)
}

fn open_with(board: Option<&str>, writes: Option<&str>, test_board: Option<&str>, here: &dyn test_board::Here) -> Launch {
    match board.map(str::trim).filter(|u| !u.is_empty()) {
        Some(url) => sign_in::launch(url, writes, here),
        None => open_from(test_board, here),
    }
}

fn open_from(test_board: Option<&str>, here: &dyn test_board::Here) -> Launch {
    if let Some(url) = test_board.map(str::trim).filter(|u| !u.is_empty()) {
        return open_test_board(url, here);
    }
    let board: next_board::SharedBoard = match (here.var("POINTMAN_SERVER"), here.var("POINTMAN_TOKEN")) {
        (Some(server), Some(token)) => {
            let board = here.board(&server, &token);
            match here.device_key(next_device::SERVICE) {
                Some(key) => {
                    board.attach_local(key.clone());
                    board.register_device(key, &token, here.folder().join(DEVICE_MARK));
                }
                None => *board.shared.device.lock().unwrap() = Some(DeviceState::Problem(next_device::Problem::NoEnclave.to_string())),
            }
            std::rc::Rc::new(std::cell::RefCell::new(board))
        }
        _ if here.var("POINTMAN_NEXT_FIXTURE").is_some_and(|v| !v.trim().is_empty()) => next_board::fixture(),
        _ => return Launch { board: next_board::empty_fixture(), status: None, test_board: None, sign_in: None, add: true },
    };
    Launch { board, status: None, test_board: None, sign_in: None, add: false }
}

/// The test board at `url`, or the fixture and why not.
fn open_test_board(url: &str, here: &dyn test_board::Here) -> Launch {
    let host = test_board::host(url).unwrap_or_else(|| url.to_string());
    let not_open = |why: String, token: Option<test_board::Source>| Launch {
        board: next_board::fixture(),
        status: Some(format!("Test board: {why}")),
        test_board: Some(test_board::Facts { host: host.clone(), token, problem: Some(why) }),
        sign_in: None,
        add: false,
    };
    if let Err(why) = test_board::allowed(url) {
        return not_open(why, None);
    }
    let Some((token, from)) = test_board::token_in(url, here) else {
        return not_open(
            format!("no token for {host}: the Keychain's {} item (account {host}), or {}", test_board::TOKEN_SERVICE, test_board::TOKEN_VAR),
            None,
        );
    };
    // a token from the Keychain is read again when core refuses it (VEL-87); one from the environment can't change
    let refresh = (from == test_board::Source::Keychain).then(|| here.refresh(test_board::TOKEN_SERVICE, &host)).flatten();
    match test_board::open_in(url, &token, here) {
        Ok(board) => Launch {
            board: std::rc::Rc::new(std::cell::RefCell::new(match refresh {
                Some(r) => board.with_refresh(r),
                None => board,
            })),
            status: Some(format!("Test board: {host}")),
            test_board: Some(test_board::Facts { host, token: Some(from), problem: None }),
            sign_in: None,
            add: false,
        },
        Err(why) => not_open(why, Some(from)),
    }
}

/// A stand-in core's ListPosts answer (oldest first, as test cores write them) in the order the request asked for,
/// as core gives it: newest first for ORDER_NEWEST (VEL-64: a thread's main stream is read newest page first).
#[cfg(test)]
pub(crate) fn in_asked_order(query: &str, mut answer: Value) -> Value {
    if query.contains("ORDER_NEWEST") {
        if let Some(posts) = answer.get_mut("posts").and_then(Value::as_array_mut) {
            posts.reverse();
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use next_board::TermFrame;

    use super::*;

    /// round 2's recorded session (tests/fixtures/term_session.jsonl): a node's frames for term_7 under a key of 32
    /// nines, with a frame sent twice, one of term_9's, and a resume
    const RECORDED: &str = include_str!("../tests/fixtures/term_session.jsonl");

    /// A live board whose core isn't there: its stream never connects, so the frames are handed in as it hands them on.
    fn board() -> LiveBoard {
        LiveBoard::open("http://127.0.0.1:9", "tok")
    }

    #[test]
    fn a_terminal_opened_here_reads_its_frames_from_the_stream_in_turn_even_those_before_its_pane() {
        let b = board();
        let frames: Vec<Value> = RECORDED.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        // its first frame beats CreateTerminal's answer; the rest come before a pane takes the stream
        route(&b.shared, frames[0].clone());
        b.keep_opened("term_7", Zeroizing::new([9; 32]));
        for f in &frames[1..] {
            route(&b.shared, f.clone());
        }
        assert!(b.terminal_stream("term_9").is_none(), "opened elsewhere: no key here");
        std::thread::sleep(Duration::from_millis(300)); // (all of it in, before its pane)
        let s = b.terminal_stream("term_7").expect("opened here");
        let mut screen = vec![];
        let mut code = None;
        while let Ok(f) = s.frames.recv_timeout(Duration::from_secs(5)) {
            match f {
                TermFrame::Bytes(bytes) => screen.extend(bytes),
                TermFrame::Closed(c) => {
                    code = Some(c);
                    break;
                }
                TermFrame::Driver(_) => {}
            }
        }
        let screen = String::from_utf8(screen).unwrap();
        assert!(screen.starts_with("\x1b[2J\x1b[H\x1b[1m> \x1b[0mVEL-47\r\n") && screen.ends_with("\x1b[0m Done\r\n"), "{screen:?}");
        assert_eq!(screen.matches("Read(lib.rs)").count(), 1, "the frame sent twice shows once");
        assert_eq!(code, Some(0));
    }

    /// VEL-105 step 5b, dd-termapp: one opened for your own terminal app goes to its relay, the frames before its answer
    /// too; its pane sees where it is and ends with it, and Close closes both. A stand-in starts no app: this process
    /// connects as attach would (outside.rs has the relay's own tests).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_terminal_opened_in_your_own_app_is_relayed_and_its_pane_says_where() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        let b = board();
        // where one opens: the pick, while it's installed
        let mut b2 = board();
        *b2.shared.outside.installed.lock().unwrap() = Some(vec![next_board::TerminalApp::Pointman, next_board::TerminalApp::Ghostty]);
        assert_eq!(b2.shared.outside.app(), next_board::TerminalApp::Pointman, "none picked");
        b2.set_terminal_app("ghostty");
        assert_eq!(b2.shared.outside.app(), next_board::TerminalApp::Ghostty);
        b2.set_terminal_app("kitty");
        assert_eq!(b2.shared.outside.app(), next_board::TerminalApp::Pointman, "not installed");

        let (tx, rx) = channel();
        let tx = std::sync::Mutex::new(tx);
        let launcher: outside::Launcher = Arc::new(move |_: next_board::TerminalApp, socket: &std::path::Path| -> Result<i32, String> {
            let mut s = UnixStream::connect(socket).map_err(|e| e.to_string())?;
            s.write_all(format!("{{\"v\": 2, \"pid\": {}}}\n", std::process::id()).as_bytes()).unwrap();
            tx.lock().unwrap().send(s).unwrap();
            Ok(std::process::id() as i32)
        });
        *b.shared.outside.launcher.lock().unwrap() = Some(launcher);
        route(&b.shared, json!({"termCtl": {"terminal": {"id": "term_7"}, "opened": {}}}));
        let titled = outside::Titled { kind: "session", machine: "mac-m4".into(), handle: Some("velocity".into()) };
        keep_outside(&b.shared, "term_7", Zeroizing::new([9; 32]), next_board::TerminalApp::Ghostty, titled);
        assert!(b.holds_terminal("term_7"));
        let s: UnixStream = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // a read that never comes fails the test rather than hanging it (the clone is the same socket)
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut line = || {
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            l
        };
        let first: Value = serde_json::from_str(&line()).unwrap();
        assert_eq!((first["kind"].as_str(), first["handle"].as_str(), first["signed"].as_bool()), (Some("session"), Some("velocity"), Some(true)));
        let early: Value = serde_json::from_str(&line()).unwrap();
        assert!(early["termCtl"]["opened"].is_object(), "the frame that beat its answer: {early}");
        let start = std::time::Instant::now();
        while b.terminal_outside("term_7").is_none_or(|o| !o.linked) {
            assert!(start.elapsed() < Duration::from_secs(5), "linked");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(b.terminal_outside("term_7"), Some(next_board::terminal_apps::Outside { app: next_board::TerminalApp::Ghostty, linked: true, failed: None }));
        assert_eq!(b.terminal_outside("term_8"), None);
        let view = b.terminal_stream("term_7").expect("its pane's");
        let v = b.version();
        b.close_outside("term_7");
        assert!(b.version() > v, "its pane draws again");
        assert_eq!(line(), "", "attach's socket ends");
        assert_eq!(view.frames.recv_timeout(Duration::from_secs(5)).unwrap(), TermFrame::Closed(0));
        assert!(!b.terminal_outside("term_7").unwrap().linked);
    }

    #[test]
    fn frames_for_terminals_nobody_here_opened_are_kept_only_a_little() {
        let b = board();
        for i in 0..(MOST_EARLY + 5) {
            route(&b.shared, json!({"termCtl": {"terminal": {"id": format!("term_{i}")}, "opened": {}}}));
        }
        for _ in 0..(MOST_PENDING + 5) {
            route(&b.shared, json!({"term": {"terminal": {"id": "term_0"}, "data": ""}}));
        }
        route(&b.shared, json!({"event": {}}));
        let early = b.shared.early.lock().unwrap();
        assert_eq!(early.len(), MOST_EARLY);
        assert_eq!(early["term_0"].len(), MOST_PENDING);
    }

    /// This Mac's node over its local API (local.rs): core has its node offline, the node says its stream to core is up,
    /// so This Mac's row is online with the node's version, and machine_away says so; the node gone, it's core's again.
    #[test]
    fn this_macs_row_follows_its_node_over_the_local_api() {
        let (url, _) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/nodes") => (200, json!({"nodes": [
                {"id": "node_4", "name": "studio", "machine": {"id": "machine_4", "name": "studio"}, "online": false, "version": "0.4.0", "via": "VIA_STREAM"},
                {"id": "node_5", "name": "nixos", "machine": {"id": "machine_5", "name": "nixos"}, "online": true, "via": "VIA_STREAM"}]})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the nodes", || b.nodes().len() == 2);
        let studio = pb::MachineRef { id: "machine_4".into(), name: "studio".into(), ..Default::default() };
        assert!(next_board::machine_away(&studio, &b.nodes()), "core has it offline");
        let said: Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>> = Arc::default();
        let mut node = local::LocalNode::new(Arc::new(|_: &str| Ok(("AAAA-BBBB-CCCC-DDDD".into(), "c2ln".into()))), Arc::new(|_| {}));
        let (keep, connects) = (said.clone(), Arc::new(AtomicU64::new(0)));
        node.connect = Arc::new(move |_: &str| {
            if connects.fetch_add(1, Ordering::Relaxed) > 0 {
                return Err("connection refused".into());
            }
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            for line in [
                json!({"t": "hello", "v": 1, "machine": "studio", "challenge": "Tm9kZQ=="}),
                json!({"t": "local_attached", "machine": "studio"}),
                json!({"t": "res", "id": 1, "ok": true, "state": {"machine": "studio", "version": "0.4.13", "core": {"up": true}}}),
            ] {
                tx.send(line.to_string()).unwrap();
            }
            *keep.lock().unwrap() = Some(tx);
            struct Socket(std::sync::mpsc::Receiver<String>);
            impl local::LocalSocket for Socket {
                fn send(&mut self, _: &str) -> Result<(), String> {
                    Ok(())
                }
                fn receive(&mut self) -> Result<Option<String>, String> {
                    match self.0.recv_timeout(Duration::from_millis(10)) {
                        Ok(t) => Ok(Some(t)),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(None),
                        Err(_) => Err("dropped".into()),
                    }
                }
                fn close(&mut self) {}
            }
            Ok(Box::new(Socket(rx)) as Box<dyn local::LocalSocket>)
        });
        node.waits = (Duration::from_millis(20), Duration::from_millis(40));
        let before = b.version();
        b.attach_local_with(node);
        wait_for("This Mac's row online", || b.nodes()[0].online);
        assert_eq!(b.nodes()[0].version.as_deref(), Some("0.4.13"), "the node's own version");
        assert!(b.nodes()[1].online, "nixos as core has it");
        assert!(!next_board::machine_away(&studio, &b.nodes()));
        assert!(b.version() > before, "the window hears it");
        // the node goes: core's word again
        said.lock().unwrap().take();
        wait_for("This Mac's row as core has it", || !b.nodes()[0].online);
        assert_eq!(b.nodes()[0].version.as_deref(), Some("0.4.0"));
    }

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn mark(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("next-live-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("device-registered")
    }

    #[test]
    fn a_device_key_core_refused_is_the_boards_to_show() {
        let b = board();
        assert_eq!(b.device_state(), None);
        let v = b.version();
        // core isn't there: the registration fails, and says so
        b.register_device(DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new())), "tok", mark("refused"));
        wait_for("word on the device key", || matches!(b.device_state(), Some(DeviceState::Problem(_))));
        let Some(DeviceState::Problem(why)) = b.device_state() else { unreachable!() };
        assert!(why.starts_with("Core didn't take this device's key:"), "{why}");
        assert!(b.version() > v, "the view draws again to show it");
    }

    /// The machine's vault key (its private key is 32 nines), as open.rs's tests have it.
    const MACHINE_PUBLIC: &str = "V9tLNZ8jrl4Ubk4lEgVnBHIlBjSMFQwUdT0Mkz0E1CE=";

    /// A stand-in core for opening from a row: one terminal open on James's iPhone (`term_5`); this Mac's device is
    /// in `state`; and once CreateTerminal has run, `term_9` too, this app's.
    fn core_with_device(fingerprint: String, state: &'static str) -> (String, next_device::stand_in::Seen) {
        core_with(fingerprint, state, None)
    }

    /// As `core_with_device`, and mac-m4's node online or not (None: core lists no nodes).
    fn core_with(fingerprint: String, state: &'static str, mac_m4_online: Option<bool>) -> (String, next_device::stand_in::Seen) {
        let opened = std::sync::atomic::AtomicBool::new(false);
        next_device::stand_in::core(move |method, path, _| {
            let route = path.split('?').next().unwrap();
            let theirs = json!({"id": "term_5", "machine": {"id": "machine_4", "name": "mac-m4"}, "kind": "KIND_SHELL",
                                "folder": "~/vel29", "device": {"id": "dev_2", "name": "James's iPhone", "current": false}});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("POST", "/v1/me/devices") => (201, json!({"device": {"id": "dev_9", "fingerprint": fingerprint, "state": state}})),
                ("GET", "/v1/me/devices") => (200, json!({"devices": [{"id": "dev_9", "fingerprint": fingerprint, "state": state}]})),
                ("GET", r) if r.ends_with("/machines") => (200, json!({"machines": [{"id": "machine_4", "name": "mac-m4", "key": MACHINE_PUBLIC}]})),
                ("GET", r) if r.ends_with("/nodes") => match mac_m4_online {
                    Some(online) => (200, json!({"nodes": [{"id": "node_4", "name": "mac-m4", "machine": {"id": "machine_4", "name": "mac-m4"}, "online": online}]})),
                    None => (200, json!({})),
                },
                ("GET", r) if r.ends_with("/terminals") => {
                    let mut list = vec![theirs];
                    if opened.load(Ordering::Relaxed) {
                        list.push(json!({"id": "term_9", "machine": {"id": "machine_4", "name": "mac-m4"}, "kind": "KIND_SHELL",
                                         "folder": "~/vel29", "device": {"id": "dev_9", "name": "Pointman on this Mac", "current": true}}));
                    }
                    (200, json!({"terminals": list}))
                }
                ("POST", r) if r.ends_with("/terminals") => {
                    opened.store(true, Ordering::Relaxed);
                    (200, json!({"terminal": {"id": "term_9", "kind": "KIND_SHELL"}}))
                }
                _ => (200, json!({})),
            }
        })
    }

    #[test]
    fn whether_this_mac_shares_its_panes_is_its_devices_shares_once_core_lists_it() {
        let signer = Arc::new(next_device::stand_in::StandIn::new());
        let key = DeviceKey::new(signer);
        let fp = key.fingerprint().unwrap();
        let shares = Arc::new(std::sync::Mutex::new(Some(true)));
        let said = shares.clone();
        let (url, _) = next_device::stand_in::core(move |method, path, _| {
            let mut this = json!({"id": "dev_9", "fingerprint": fp, "state": "STATE_JOINED"});
            if let Some(on) = *said.lock().unwrap() {
                this["shares"] = json!(on);
            }
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("POST", "/v1/me/devices") => (201, json!({"device": this})),
                ("GET", "/v1/me/devices") => (200, json!({"devices": [{"id": "dev_2", "fingerprint": "0000-0000-0000-0000", "state": "STATE_ROOT", "shares": false}, this]})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        assert_eq!(b.shares_panes(), None, "not listed yet: no row");
        b.register_device(key, "tok", mark("shares"));
        wait_for("this Mac's shares", || b.shares_panes() == Some(true));
        // left out: it keeps its own (BoardV1's sharePanes reads it so), asked again when a device changes
        *shares.lock().unwrap() = None;
        let event = serde_json::from_value::<next_board::pb::Event>(json!({"deviceUpdated": {"device": {"id": "dev_9"}}})).unwrap();
        crate::apply(&b.shared, event);
        wait_for("asked again", || b.shares_panes() == Some(false));
    }

    #[test]
    fn while_this_macs_device_waits_a_row_asks_for_it_to_be_approved_and_opens_nothing() {
        let signer = Arc::new(next_device::stand_in::StandIn::new());
        let key = DeviceKey::new(signer);
        let (url, seen) = core_with_device(key.fingerprint().unwrap(), "STATE_WAITING");
        let b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        b.register_device(key, "tok", mark("waiting"));
        wait_for("the device's state", || b.device_state() == Some(DeviceState::Waiting));
        wait_for("the terminals", || !b.terminals().is_empty());
        let row = b.terminals()[0].clone();
        assert_eq!((row.id.as_str(), row.machine.name.as_str()), ("term_5", "mac-m4"));
        assert!(!b.holds_terminal("term_5"), "opened on the iPhone: its key is there");
        assert_eq!(next_board::row_action(b.holds_terminal(&row.id), false, b.device_state().as_ref()), next_board::RowAction::Approve);
        assert_eq!(next_board::row_state(&row, false, false, b.device_state().as_ref()).as_deref(), Some("On James's iPhone"));
        assert_eq!(b.open_terminal(&row), Err(next_board::APPROVE.to_string()));
        std::thread::sleep(Duration::from_millis(300));
        let asked = seen.lock().unwrap().clone();
        assert!(asked.iter().all(|(m, p, _)| !(m == "POST" && p.ends_with("/terminals")) && !p.ends_with("/machines")),
                "nothing sealed, nothing opened: {asked:?}");
        assert_eq!(b.key_check(), None);
    }

    #[test]
    fn once_this_macs_device_is_in_a_row_opens_one_like_it_here_after_its_machine_key_is_checked() {
        let signer = Arc::new(next_device::stand_in::StandIn::new());
        let key = DeviceKey::new(signer);
        let fp = key.fingerprint().unwrap();
        let (url, seen) = core_with_device(fp.clone(), "STATE_JOINED");
        let b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        b.register_device(key, "tok", mark("in"));
        wait_for("the device's state", || b.device_state() == Some(DeviceState::In));
        wait_for("the terminals", || !b.terminals().is_empty());
        let row = b.terminals()[0].clone();
        assert_eq!(next_board::row_action(false, false, b.device_state().as_ref()), next_board::RowAction::OpenHere);
        assert_eq!(b.open_terminal(&row), Ok(()));
        // the machine's key, never seen here: the person is asked first, and nothing is sealed meanwhile
        wait_for("the key check", || b.key_check().is_some());
        let check = b.key_check().unwrap();
        assert_eq!(check, KeyCheck { machine: "mac-m4".into(), fingerprint: next_device::trust::fingerprint_of_key(MACHINE_PUBLIC).unwrap() });
        assert!(seen.lock().unwrap().iter().all(|(m, p, _)| !(m == "POST" && p.ends_with("/terminals"))));
        b.answer_key_check(true);
        wait_for("this app's terminal", || b.holds_terminal("term_9") && b.terminals().iter().any(|t| t.id == "term_9"));
        assert_eq!(b.key_check(), None);
        assert_eq!(b.open_problem(), None);
        assert_eq!(next_board::row_action(b.holds_terminal("term_9"), false, b.device_state().as_ref()), next_board::RowAction::Show);
        // what was opened: one like the iPhone's (its machine, kind and folder), signed by this Mac's device
        let asked = seen.lock().unwrap().clone();
        let (_, _, req) = asked.iter().find(|(m, p, _)| m == "POST" && p.ends_with("/terminals")).unwrap();
        assert_eq!((req["machine"]["id"].as_str(), req["kind"].as_str(), req["folder"].as_str()), (Some("machine_4"), Some("KIND_SHELL"), Some("~/vel29")));
        assert_eq!(req["signed"]["device"].as_str(), Some(fp.as_str()));
        assert!(b.terminal_stream("term_9").is_some());
    }

    #[test]
    fn a_machine_key_the_person_turns_down_opens_nothing_and_says_why() {
        let key = DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new()));
        let (url, seen) = core_with_device(key.fingerprint().unwrap(), "STATE_ROOT");
        let b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        b.register_device(key, "tok", mark("declined"));
        wait_for("the device's state", || b.device_state() == Some(DeviceState::In));
        wait_for("the terminals", || !b.terminals().is_empty());
        b.open_terminal(&b.terminals()[0]).unwrap();
        wait_for("the key check", || b.key_check().is_some());
        b.answer_key_check(false);
        wait_for("why", || b.open_problem().is_some());
        assert!(b.open_problem().unwrap().contains("wasn't confirmed"), "{:?}", b.open_problem());
        assert!(seen.lock().unwrap().iter().all(|(m, p, _)| !(m == "POST" && p.ends_with("/terminals"))));
    }

    #[test]
    fn a_row_on_a_machine_thats_offline_is_away_and_opens_nothing_until_its_node_is_back() {
        let key = DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new()));
        let (url, seen) = core_with(key.fingerprint().unwrap(), "STATE_JOINED", Some(false));
        let b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        b.register_device(key, "tok", mark("away"));
        wait_for("the device's state", || b.device_state() == Some(DeviceState::In));
        wait_for("the terminals and nodes", || !b.terminals().is_empty() && !b.nodes().is_empty());
        let row = b.terminals()[0].clone();
        let away = next_board::machine_away(&row.machine, &b.nodes());
        assert!(away, "mac-m4's node is offline");
        assert_eq!(next_board::row_action(false, away, b.device_state().as_ref()), next_board::RowAction::Away);
        assert_eq!(next_board::row_state(&row, false, away, b.device_state().as_ref()).as_deref(), Some("Away"));
        assert_eq!(b.open_terminal(&row), Err("mac-m4 is away: it's offline.".to_string()));
        std::thread::sleep(Duration::from_millis(300));
        assert!(seen.lock().unwrap().iter().all(|(m, p, _)| !(m == "POST" && p.ends_with("/terminals")) && !p.ends_with("/machines")),
                "nothing sealed, nothing opened");

        // the stream says it's back (NodeUpdated with the node as it is now): the row opens again, with no reload
        let v = b.version();
        let event: pb::Event = serde_json::from_value(json!({"nodeUpdated": {"node": {"id": "node_4"},
            "now": {"id": "node_4", "name": "mac-m4", "machine": {"id": "machine_4", "name": "mac-m4"}, "online": true}}}))
        .unwrap();
        apply(&b.shared, event);
        assert!(b.version() > v, "the view draws again");
        let away = next_board::machine_away(&row.machine, &b.nodes());
        assert!(!away);
        assert_eq!(next_board::row_action(false, away, b.device_state().as_ref()), next_board::RowAction::OpenHere);
        assert_eq!(b.nodes().len(), 1, "updated in place");
    }

    /// Core's `pane.controlled` (as the stream sends it) is kept for the banner, and one with no `until` ends it; the
    /// view draws again each time.
    #[test]
    fn pane_controlled_keeps_a_grant_until_one_ends_it() {
        let (url, _) = next_device::stand_in::core(|_, _, _| (200, json!({})));
        let b = LiveBoard::open(&url, "tok");
        let until = next_board::controlled::rfc3339(next_board::unix_now() + 3600);
        let said = |until: Option<&str>| -> pb::Event {
            let mut c = json!({"pane": {"id": "pane_31"}, "machine": {"name": "studio"}, "extension": {"id": "screen"},
                "by": {"id": "mem_9", "name": "james"}, "device": {"id": "dev_4", "name": "James's iPad"}});
            if let Some(u) = until {
                c["until"] = json!(u);
            }
            serde_json::from_value(json!({"paneControlled": c})).unwrap()
        };
        let v = b.version();
        apply(&b.shared, said(Some(&until)));
        assert!(b.version() > v, "the view draws again");
        let now = next_board::unix_now();
        let c = b.controlled();
        let here = c.here(Some("studio"), None, now);
        assert_eq!(here.len(), 1);
        assert_eq!(next_board::controlled::words(here[0], None), "@james is controlling this Mac from James's iPad");
        assert!(c.here(Some("nixos"), None, now).is_empty(), "another Mac's banner shows nothing");
        apply(&b.shared, said(None));
        assert!(b.controlled().here(Some("studio"), None, now).is_empty(), "ended");
    }

    #[test]
    fn a_command_goes_to_core_with_its_thread() {
        assert_eq!(
            run_command_request("token", "create ci", Some("ch_28818")),
            json!({"command": "token", "args": "create ci", "channel": {"id": "ch_28818"}})
        );
        assert_eq!(run_command_request("member", "", None), json!({"command": "member", "args": ""}));
    }

    /// Counting a thread the board hasn't loaded yet (opening it from the Inbox) says 0 and asks core for its posts,
    /// without locking the board up: the count once held the board's lock through posts(), which takes it again.
    #[test]
    fn counting_a_thread_not_loaded_yet_asks_for_its_posts_and_doesnt_lock_the_board_up() {
        let (url, _seen) = next_device::stand_in::core(|method, path, _| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [{"id": "post_1", "channel": {"id": "ch_9"}}]})),
                _ => (200, json!({})),
            }
        });
        let (tx, rx) = std::sync::mpsc::channel();
        // (on a thread of its own, so a board that locks itself up fails the test rather than hanging it)
        std::thread::spawn(move || {
            let b = LiveBoard::open(&url, "tok");
            let first = b.post_count("ch_9");
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while b.post_count("ch_9") == 0 && std::time::Instant::now() < end {
                std::thread::sleep(Duration::from_millis(30));
            }
            let _ = tx.send((first, b.post_count("ch_9")));
        });
        let (first, then) = rx.recv_timeout(Duration::from_secs(20)).expect("post_count locked the board up");
        assert_eq!(first, 0, "not loaded yet");
        assert_eq!(then, 1, "asked for, then counted");
    }

    /// Your channels come a page at a time: 450 of them in three pages of 200, and the first load goes on to the inbox
    /// after them. One of the Inbox's that isn't yours is read by itself.
    #[test]
    fn your_channels_come_in_pages_and_the_first_load_goes_on_to_the_inbox() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let arg = |key: &str| {
                query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| k.ends_with(key)).map(|(_, v)| v.to_string()))
            };
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    let limit: usize = arg("limit").and_then(|l| l.parse().ok()).unwrap_or(50);
                    let start: usize = arg("after").and_then(|a| a.trim_start_matches("ch_").parse().ok()).unwrap_or(0);
                    let end = (start + limit).min(450);
                    let channels: Vec<Value> =
                        (start + 1..=end).map(|i| json!({"id": format!("ch_{i}"), "kind": "KIND_CHANNEL", "name": format!("c{i}")})).collect();
                    let page = if end < 450 { json!({"next": format!("ch_{end}")}) } else { json!({}) };
                    (200, json!({"channels": channels, "page": page}))
                }
                ("GET", "/v1/workspaces/ws_1/channels/ch_900") => (200, json!({"channel": {"id": "ch_900", "kind": "KIND_CHANNEL", "name": "Not mine"}})),
                ("GET", r) if r.contains("inbox") => {
                    (200, json!({"items": [{"post": {"id": "post_1", "channel": {"id": "ch_440"}}}, {"post": {"id": "post_2", "channel": {"id": "ch_900"}}}]}))
                }
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        assert_eq!((b.channels().len(), b.channels_load()), (450, ListLoad::Loaded), "every page");
        let asked: Vec<String> =
            seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.split('?').next() == Some("/v1/workspaces/ws_1/channels")).map(|(_, p, _)| p.clone()).collect();
        assert!(asked.len() >= 3 && asked[1].contains("after=ch_200") && asked[2].contains("after=ch_400"), "{asked:?}");
        assert_eq!(b.inbox().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["ch_440", "ch_900"], "the inbox, after the channels");
        assert!(!b.channels().iter().any(|c| c.id == "ch_900"), "not one of yours");
    }

    /// VEL-197: a thread read stays in the Inbox, read, until core's next answer says otherwise: core's ListInbox keeps
    /// read items, so the row you opened doesn't leave the list under you.
    #[test]
    fn a_thread_read_stays_in_the_inbox_till_core_says_otherwise() {
        let (url, _) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [
                {"id": "ch_2", "kind": "KIND_CHANNEL", "name": "Two", "unread": 3},
                {"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Three", "unread": 1}]})),
            ("GET", r) if r.contains("inbox") => {
                (200, json!({"items": [{"post": {"id": "post_1", "channel": {"id": "ch_2"}}}, {"post": {"id": "post_2", "channel": {"id": "ch_3"}}}]}))
            }
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        let rows = |b: &LiveBoard| b.inbox().iter().map(|t| (t.id.clone(), t.unread)).collect::<Vec<_>>();
        assert_eq!(rows(&b), [("ch_2".to_string(), 3), ("ch_3".to_string(), 1)], "both unread");
        b.read("ch_2");
        assert_eq!(rows(&b), [("ch_2".to_string(), 0), ("ch_3".to_string(), 1)], "read, it's still in the Inbox");
    }

    /// MB-1125: what's likely opened next is read before it is: a channel with something unread or an @ for you, and one
    /// in the Inbox, show at once when opened; a channel with nothing new isn't read till it's opened.
    #[test]
    fn unread_channels_and_the_inboxs_are_read_before_theyre_opened() {
        let (url, seen) = next_device::stand_in::core_parallel(|method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let of = query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| k.ends_with("channel")).map(|(_, v)| v.to_string()));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [
                    {"id": "ch_2", "kind": "KIND_CHANNEL", "name": "Two", "unread": 3},
                    {"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Three"},
                    {"id": "ch_4", "kind": "KIND_CHANNEL", "name": "Four", "mentions": 1},
                    {"id": "ch_5", "kind": "KIND_CHANNEL", "name": "Five"}]})),
                ("GET", r) if r.contains("inbox") => (200, json!({"items": [{"post": {"id": "post_5", "channel": {"id": "ch_5"}}}]})),
                ("GET", "/v1/workspaces/ws_1/posts") => {
                    let c = of.unwrap_or_default();
                    (200, json!({"posts": [{"id": format!("post_{}", &c[3..]), "channel": {"id": c}}]}))
                }
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        let read = |c: &str| seen.lock().unwrap().iter().any(|(m, p, _)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/posts") && p.contains(c));
        wait_for("the unread and the Inbox's read", || ["ch_2", "ch_4", "ch_5"].iter().all(|c| read(c)));
        wait_for("held", || b.shared.reads.lock().unwrap().is_empty());
        for c in ["ch_2", "ch_4", "ch_5"] {
            assert_eq!(b.posts(c).len(), 1, "{c} at once, no read to wait for");
        }
        assert!(!read("ch_3"), "nothing new in it: read when it's opened");
    }

    /// A channel that isn't in your list is asked for once (GetChannel) when something needs it, and one core won't give
    /// isn't asked for again each time a view draws.
    #[test]
    fn a_channel_not_in_your_list_is_read_by_itself_and_a_refused_one_is_asked_once() {
        let (url, seen) = next_device::stand_in::core(|method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", "/v1/workspaces/ws_1/channels/ch_7") => (200, json!({"channel": {"id": "ch_7", "kind": "KIND_CHANNEL", "name": "Found"}})),
            ("GET", "/v1/workspaces/ws_1/channels/ch_8") => (404, json!({"error": {"code": "not_found", "message": "no such channel"}})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        let gets = |id: &str| seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains(&format!("/channels/{id}"))).count();
        assert_eq!(b.channel("ch_7"), None, "not here yet: asked");
        wait_for("GetChannel's answer", || b.channel("ch_7").is_some());
        assert_eq!(b.channel("ch_7").map(|c| next_board::title(&c)).as_deref(), Some("Found"));
        assert_eq!(b.channel("ch_8"), None);
        wait_for("the refusal", || b.shared.state.lock().unwrap().channels_gone.contains("ch_8"));
        for _ in 0..5 {
            assert_eq!(b.channel("ch_8"), None);
            std::thread::sleep(Duration::from_millis(60));
        }
        assert_eq!((gets("ch_7"), gets("ch_8")), (1, 1), "each once");
        // an address that isn't a channel's id asks core nothing
        assert_eq!(b.channel("task:task_4"), None);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(gets("task"), 0);
    }

    /// VEL-226: a thread's faces and names come from the members its posts' pages link, every page's and its side
    /// threads' kept (page 2 never drops page 1's), then the workspace's for one no page linked, each member once and
    /// a linked one as core linked it. Before, the live board kept none: every face was initials.
    #[test]
    fn a_threads_linked_members_are_every_pages_and_side_threads_then_the_workspaces() {
        let face = |id: &str, handle: &str, sha: &str| json!({"id": id, "kind": "KIND_PERSON", "handle": handle, "avatarUrl": format!("/media/{sha}/avatar.webp?e=1&s=x")});
        let (url, _seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split_once('?').unwrap_or((path, ""))) {
            ("GET", ("/v1/workspaces/ws_1/posts", q)) if q.contains("in_thread=") => (200, json!({"posts": [], "linked": {"members": [face("mem_8", "side", "c3")]}})),
            ("GET", ("/v1/workspaces/ws_1/posts", q)) if q.contains("after=post_2") => (200, json!({
                "posts": [{"id": "post_1", "channel": {"id": "ch_1"}, "author": {"id": "mem_6"}}],
                "linked": {"members": [face("mem_6", "older", "b2")]}})),
            ("GET", ("/v1/workspaces/ws_1/posts", _)) => (200, json!({
                "posts": [{"id": "post_2", "channel": {"id": "ch_1"}, "author": {"id": "mem_5"}}],
                "linked": {"members": [face("mem_5", "james", "a1")]}, "page": {"next": "post_2"}})),
            ("GET", ("/v1/workspaces/ws_1/members", _)) => (200, json!({"members": [
                {"id": "mem_5", "kind": "KIND_PERSON", "handle": "james"}, face("mem_9", "watching", "d4")]})),
            ("GET", ("/v1/me", _)) => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        wait_for("its newest page", || b.posts("ch_1").len() == 1 && !b.posts_loading("ch_1"));
        // (scrolled to its top: MB-1125)
        assert!(b.older("ch_1", None));
        wait_for("both pages", || b.posts("ch_1").len() == 2);
        b.side_posts("ch_1", "post_2");
        let pictures = || {
            let mut got: Vec<(String, String)> =
                b.linked("ch_1").members.iter().map(|m| (m.id.clone(), m.avatar_url.clone().unwrap_or_default())).collect();
            got.sort();
            got
        };
        wait_for("the side thread's and the workspace's", || pictures().len() == 4);
        let sha = |p: &str| p.split('/').nth(2).unwrap_or_default().to_string();
        let got: Vec<(String, String)> = pictures().into_iter().map(|(id, p)| (id, sha(&p))).collect();
        assert_eq!(got, [("mem_5", "a1"), ("mem_6", "b2"), ("mem_8", "c3"), ("mem_9", "d4")].map(|(a, b)| (a.to_string(), b.to_string())));
    }

    /// A channel's row says its newest post: ListChannels' `linked.posts` by the channel's `last_post`, its author's
    /// handle and name from `linked.members`, the preview's first line, when. None for a channel with no last post, one whose post or author core didn't link, and one whose last post has gone since.
    #[test]
    fn a_channels_last_post_is_read_from_list_channels_linked_post_and_member() {
        let gone = Arc::new(AtomicBool::new(false));
        let later = gone.clone();
        let (url, _seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split_once('?').map_or(path, |(r, _)| r)) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", r) if r.ends_with("/channels") => {
                let mut release = json!({"id": "ch_1", "kind": "KIND_CHANNEL", "name": "Release", "lastPostAt": "2026-11-08T09:30:00Z"});
                if !later.load(Ordering::Relaxed) {
                    release["lastPost"] = json!({"id": "post_7"});
                }
                (200, json!({"channels": [
                    release,
                    {"id": "ch_2", "kind": "KIND_CHANNEL", "name": "Quiet"},
                    {"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Unlinked", "lastPost": {"id": "post_404"}},
                    {"id": "ch_4", "kind": "KIND_CHANNEL", "name": "Stranger", "lastPost": {"id": "post_8"}},
                    {"id": "ch_5", "kind": "KIND_CHANNEL", "name": "Nameless", "lastPost": {"id": "post_9"}}],
                  "linked": {
                    "posts": [
                        {"id": "post_7", "channel": {"id": "ch_1"}, "author": {"id": "mem_5", "name": "airlane"},
                         "preview": "  Notarised and live.\nRelease 18 is out.", "createdAt": "2026-11-08T09:30:00Z"},
                        {"id": "post_8", "channel": {"id": "ch_4"}, "author": {"id": "mem_404"}, "preview": "who?", "createdAt": "2026-11-08T09:00:00Z"},
                        {"id": "post_9", "channel": {"id": "ch_5"}, "author": {"id": "mem_6"}, "preview": "hi", "createdAt": "2026-11-08T08:00:00Z"}],
                    "members": [{"id": "mem_5", "kind": "KIND_AGENT", "handle": "airlane", "name": "Airlane"},
                                {"id": "mem_6", "kind": "KIND_AGENT", "handle": "quiet-one"}]}}))
            }
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        let release = LastPost { author: "airlane".into(), author_name: "Airlane".into(), preview: "Notarised and live.".into(), at: 1_794_130_200 };
        assert_eq!(b.thread_last_post("ch_1"), Some(release));
        assert_eq!(b.thread_last_post("ch_2"), None, "no post yet");
        assert_eq!(b.thread_last_post("ch_3"), None, "its post not linked");
        assert_eq!(b.thread_last_post("ch_4"), None, "its author not linked (Swift's guard)");
        assert_eq!(b.thread_last_post("ch_5").map(|p| (p.author, p.author_name)), Some(("quiet-one".into(), "quiet-one".into())), "no name: the handle");
        gone.store(true, Ordering::Relaxed);
        let v = b.version();
        b.refresh();
        wait_for("the threads again", || b.version() > v && b.thread_last_post("ch_1").is_none());
    }

    /// Your channels say Loading until core first answers ListChannels, then Loaded; the projects the same for
    /// ListProjects.
    #[test]
    fn your_channels_and_the_projects_are_loading_until_core_answers_then_loaded() {
        let (url, _seen) = slow_core(1, 1_500, 0, 0);
        let b = LiveBoard::open(&url, "tok");
        assert_eq!((b.channels_load(), b.projects_load()), (ListLoad::Loading, ListLoad::Loading), "not answered yet");
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(b.channels_load(), ListLoad::Loading, "they take 1.5 s");
        wait_for("the first load", || b.loaded());
        assert_eq!((b.channels_load(), b.projects_load()), (ListLoad::Loaded, ListLoad::Loaded));
        assert_eq!(b.channels().len(), 1);
    }

    /// A stand-in core whose ListChannels and ListProjects answer, then refuse with these words while
    /// `refuse` is set, then answer again once it's not.
    fn refusing_core(refuse: Arc<AtomicBool>) -> String {
        next_device::stand_in::core(move |method, path, _| {
            let no = refuse.load(Ordering::Relaxed);
            let refused = |words: &str| (422, json!({"error": {"code": "invalid_request", "message": words}}));
            match (method, path.split_once('?').map_or(path, |(r, _)| r)) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/channels") && no => refused("channels are resting"),
                ("GET", r) if r.ends_with("/channels") => (200, json!({"channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "Release"}]})),
                ("GET", r) if r.ends_with("/projects") && no => refused("projects are resting"),
                ("GET", r) if r.ends_with("/projects") => (200, json!({"projects": [{"id": "project_1", "key": "VEL"}]})),
                _ => (200, json!({})),
            }
        })
        .0
    }

    /// A ListChannels core refuses makes your channels Failed, in core's words and not offline, while the ones
    /// it had still show; the next that's answered makes them Loaded again. The projects the same for ListProjects.
    #[test]
    fn a_refused_list_is_failed_in_cores_words_not_offline_and_keeps_what_it_had_till_one_is_answered() {
        let refuse = Arc::new(AtomicBool::new(false));
        let mut b = LiveBoard::open(&refusing_core(refuse.clone()), "tok");
        wait_for("the first load", || b.loaded());
        assert_eq!((b.channels_load(), b.projects_load()), (ListLoad::Loaded, ListLoad::Loaded));
        refuse.store(true, Ordering::Relaxed);
        b.refresh();
        let words = |why: &str| ListLoad::Failed { why: why.into(), offline: false };
        wait_for("both refused", || b.channels_load() != ListLoad::Loaded && b.projects_load() != ListLoad::Loaded);
        assert_eq!(b.channels_load(), words("channels are resting"));
        assert_eq!(b.channels().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["ch_1"], "the channels it had");
        // (the projects aren't looked at once the channels are refused: they say why too)
        assert_eq!(b.projects_load(), words("channels are resting"));
        assert_eq!(b.projects().len(), 1, "the projects it had");
        refuse.store(false, Ordering::Relaxed);
        b.refresh();
        wait_for("answered again", || b.channels_load() == ListLoad::Loaded && b.projects_load() == ListLoad::Loaded);
    }

    /// With core out of reach your channels and the projects are Failed and offline, saying so.
    #[test]
    fn a_list_core_cant_be_reached_for_is_failed_and_offline() {
        let b = board();
        let end = std::time::Instant::now() + Duration::from_secs(90);
        while b.channels_load() == ListLoad::Loading || b.projects_load() == ListLoad::Loading {
            assert!(std::time::Instant::now() < end, "still loading: {:?} {:?}", b.channels_load(), b.projects_load());
            std::thread::sleep(Duration::from_millis(100));
        }
        for load in [b.channels_load(), b.projects_load()] {
            let ListLoad::Failed { why, offline } = load else { panic!("{load:?}") };
            assert!(offline, "{why}");
            assert!(why.starts_with("can't reach http://127.0.0.1:9"), "{why}");
        }
    }

    /// A stand-in core with `channels` channels that take `channels_ms` to list (the first load), the first of them, ch_9, of `posts` posts (post_1 the oldest) that take `posts_ms` a page, newest first or oldest first as asked. It
    /// answers calls at once, as core does: the first load's ListChannels doesn't hold up a channel's posts.
    fn slow_core(channels: usize, channels_ms: u64, posts: usize, posts_ms: u64) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core_parallel(move |method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let arg = |key: &str| {
                query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| k.ends_with(key)).map(|(_, v)| v.to_string()))
            };
            let post = |i: usize| json!({"id": format!("post_{i}"), "channel": {"id": "ch_9"}, "blocks": [{"text": {"markdown": format!("post {i}")}}]});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    std::thread::sleep(Duration::from_millis(channels_ms));
                    let all: Vec<Value> = (0..channels).map(|c| json!({"id": format!("ch_{}", 9 + c), "kind": "KIND_CHANNEL", "name": format!("c{c}")})).collect();
                    (200, json!({"channels": all}))
                }
                ("GET", "/v1/workspaces/ws_1/posts") => {
                    std::thread::sleep(Duration::from_millis(posts_ms));
                    let limit: usize = arg("limit").and_then(|l| l.parse().ok()).unwrap_or(50);
                    let after: Option<usize> = arg("after").and_then(|a| a.trim_start_matches("post_").parse().ok());
                    let newest = arg("order").is_some_and(|o| o == "ORDER_NEWEST");
                    let ids: Vec<usize> = if newest {
                        let from = after.map_or(posts, |a| a - 1);
                        (1..=from).rev().take(limit).collect()
                    } else {
                        let from = after.map_or(1, |a| a + 1);
                        (from..=posts).take(limit).collect()
                    };
                    let more = ids.last().is_some_and(|l| if newest { *l > 1 } else { *l < posts });
                    let page = if more { json!({"next": format!("post_{}", ids.last().unwrap())}) } else { json!({}) };
                    (200, json!({"posts": ids.into_iter().map(post).collect::<Vec<_>>(), "page": page}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn posts_asked(seen: &next_device::stand_in::Seen) -> usize {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/posts")).count()
    }

    /// VEL-64: a long thread opened with nothing here shows its newest 50 posts after one call, saying it's still
    /// loading, beside the first load rather than behind it; its older pages follow, and it ends with every post,
    /// oldest first. It waited for the first load and then every page (core takes about 2 s a page on a real board,
    /// and a minute for the first load's threads), blank all the while.
    #[test]
    fn a_long_thread_opens_on_its_newest_posts_after_one_call_and_its_older_ones_follow() {
        let (url, seen) = slow_core(3, 3_000, 450, 150);
        let b = LiveBoard::open(&url, "tok");
        let clicked = std::time::Instant::now();
        assert!(b.posts("ch_9").is_empty(), "nothing here yet: asked");
        assert!(b.posts_loading("ch_9"), "and it says so");
        wait_for("the newest posts", || !b.posts("ch_9").is_empty());
        let (shown, asked) = (clicked.elapsed(), posts_asked(&seen));
        let first = b.posts("ch_9");
        assert!(asked <= 2, "shown after one call (the next may be on its way): {asked}");
        assert_eq!((first.len(), first.last().map(|p| p.id.as_str())), (50, Some("post_450")), "the newest 50 alone, oldest first");
        assert!(shown < Duration::from_millis(1_500), "beside the first load (its channels take 3 s): {shown:?}");
        wait_for("its fill", || !b.posts_loading("ch_9"));
        // MB-1125: the newest page of 200, not all its history; older pages come as they're scrolled to
        let ids = |b: &LiveBoard| b.posts("ch_9").iter().map(|p| number(&p.id)).collect::<Vec<_>>();
        assert_eq!(ids(&b), (251..=450).collect::<Vec<_>>(), "the newest 200, oldest first");
        assert!(b.older("ch_9", None), "older ones are coming");
        wait_for("the next page", || b.posts("ch_9").len() == 400);
        assert!(b.older("ch_9", None));
        wait_for("its first post", || b.posts("ch_9").len() == 450);
        assert_eq!(ids(&b), (1..=450).collect::<Vec<_>>(), "every post, oldest first");
        assert!(!b.older("ch_9", None), "none older: nothing asked");
    }

    /// MB-1125: a link to a post far up a thread (a search hit, a banner) reads back to it, and the thread holds every
    /// post from it to the newest, in order. One newer than the oldest held that isn't here (a side thread's reply)
    /// asks for nothing.
    #[test]
    fn a_link_far_up_a_thread_reads_back_to_its_post() {
        let (url, seen) = slow_core(1, 0, 1_000, 0);
        let b = LiveBoard::open(&url, "tok");
        let _ = b.posts("ch_9");
        wait_for("its newest page and fill", || b.posts("ch_9").len() == 200 && !b.posts_loading("ch_9"));
        let before = posts_asked(&seen);
        assert!(!b.older("ch_9", Some("post_900")), "newer than the oldest held: not in its main stream");
        assert!(b.older("ch_9", Some("post_350")));
        wait_for("post_350", || b.posts("ch_9").iter().any(|p| p.id == "post_350"));
        wait_for("done reading", || !b.shared.state.lock().unwrap().asked.iter().any(|w| matches!(w, Want::OlderPosts(..))));
        let ids: Vec<u64> = b.posts("ch_9").iter().map(|p| number(&p.id)).collect();
        assert_eq!(ids, (201..=1_000).collect::<Vec<_>>(), "back to it a page at a time, no gaps, no more");
        assert_eq!(posts_asked(&seen) - before, 3, "three pages of 200");
    }

    /// MB-1125: a thread opened while another's older pages are still coming is shown after its own first page, not
    /// behind the other's whole stream (James's side thread waited 6 s behind ch_1018's eight pages), and the first
    /// still ends with every post, saying it's loading till then.
    #[test]
    fn a_click_is_shown_after_its_own_first_page_while_another_threads_history_fills() {
        let (url, seen) = slow_core(3, 0, 2_000, 300);
        let b = LiveBoard::open(&url, "tok");
        let _ = b.posts("ch_9");
        wait_for("ch_9's newest posts", || !b.posts("ch_9").is_empty());
        assert!(b.posts_loading("ch_9"), "its older pages are coming");
        let clicked = std::time::Instant::now();
        let _ = b.posts("ch_10");
        wait_for("ch_10's newest posts", || !b.posts("ch_10").is_empty());
        let shown = clicked.elapsed();
        // ch_9's ten pages of 200 take 3 s on the fill lane; ch_10's one page 0.3 s on the open lane
        assert!(shown < Duration::from_millis(1_500), "not behind ch_9's history: {shown:?}");
        wait_for_long(|| !b.posts_loading("ch_9") && !b.posts_loading("ch_10"));
        assert_eq!((b.posts("ch_9").len(), b.posts("ch_10").len()), (200, 200), "both end with their newest page");
        // a first page and a fill each (the first load may read a thread held by then once more)
        assert!(posts_asked(&seen) <= 6, "{}", posts_asked(&seen));
    }

    /// The click-to-content timing for VEL-64's report, with a real board's delays (ignored: it takes a minute):
    /// V64_CHANNELS, V64_THREADS_MS, V64_POSTS, V64_POSTS_MS. Prints when the thread's first posts and all its posts
    /// were here, from the click, a click at once after launch and a click after the first load.
    #[test]
    #[ignore]
    fn v64_click_to_content_timing() {
        let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let (channels, threads_ms, posts, posts_ms) =
            (env("V64_CHANNELS", 45) as usize, env("V64_THREADS_MS", 1_250), env("V64_POSTS", 302) as usize, env("V64_POSTS_MS", 2_200));
        for when in ["at launch", "after the first load"] {
            let (url, _seen) = slow_core(channels, threads_ms, posts, posts_ms);
            let b = LiveBoard::open(&url, "tok");
            if when != "at launch" {
                wait_for_long(|| b.loaded());
            }
            let clicked = std::time::Instant::now();
            let _ = b.posts("ch_9");
            wait_for_long(|| !b.posts("ch_9").is_empty());
            let first = clicked.elapsed();
            wait_for_long(|| b.posts("ch_9").len() == posts);
            println!("v64 {when}: first posts {:.2} s, all {posts} {:.2} s", first.as_secs_f64(), clicked.elapsed().as_secs_f64());
        }
    }

    fn wait_for_long(mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(300);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// VEL-66: the Inbox's channels that aren't yours are read six at a time (a real board answers each in about 0.3 s,
    /// most of it the network's): 12 that take 300 ms each come in two rounds, never more than six asked at once, and one
    /// core refuses is that channel's trouble: the rest are there and the first load ends.
    #[test]
    fn the_inboxs_other_channels_are_read_six_at_a_time_and_one_refused_doesnt_stop_it() {
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (n2, m2) = (now.clone(), most.clone());
        let (url, _seen) = next_device::stand_in::core_parallel(move |method, path, _| {
            let route = path.split('?').next().unwrap();
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.contains("/channels/ch_") => {
                    let at_once = n2.fetch_add(1, Ordering::SeqCst) + 1;
                    m2.fetch_max(at_once, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(300));
                    n2.fetch_sub(1, Ordering::SeqCst);
                    let id = r.rsplit('/').next().unwrap();
                    if id == "ch_3" {
                        return (403, json!({"error": {"code": "permission_denied", "message": "not a member"}}));
                    }
                    (200, json!({"channel": {"id": id, "kind": "KIND_CHANNEL", "name": id}}))
                }
                ("GET", r) if r.contains("inbox") => {
                    (200, json!({"items": (0..12).map(|c| json!({"post": {"id": format!("post_{c}"), "channel": {"id": format!("ch_{c}")}}})).collect::<Vec<_>>()}))
                }
                _ => (200, json!({})),
            }
        });
        let opened = std::time::Instant::now();
        let b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        let took = opened.elapsed();
        let most = most.load(Ordering::SeqCst);
        let at_once = AT_ONCE.load(Ordering::Relaxed);
        assert!((4..=at_once).contains(&most), "{most} channels asked at once");
        assert!(took < Duration::from_millis(1_500), "12 channels in rounds of 6: {took:?}");
        assert_eq!(b.inbox().len(), 11, "all but the refused one");
        assert!(b.inbox().iter().all(|c| c.id != "ch_3"));
    }

    /// VEL-66's timing inside Next, on one client's kept connections, against a board (ignored: it needs one): V66_URL
    /// and V66_TOKEN, read-only (the client withholds every write). Prints the first load's time and a thread's
    /// click-to-first-posts after it (V66_THREAD).
    #[test]
    #[ignore]
    fn v66_first_load_and_click_timing() {
        let (url, token) = (std::env::var("V66_URL").expect("V66_URL"), std::env::var("V66_TOKEN").expect("V66_TOKEN"));
        let thread = std::env::var("V66_THREAD").unwrap_or_else(|_| "ch_28818".into());
        let opened = std::time::Instant::now();
        let b = LiveBoard::with_client(Client::new(&url, &token).with_writes(pointman_client::Writes::None));
        wait_for_long(|| b.loaded());
        let loaded = opened.elapsed();
        let channels = b.channels().len();
        let clicked = std::time::Instant::now();
        let _ = b.posts(&thread);
        wait_for_long(|| !b.posts(&thread).is_empty());
        println!("v66 first load {:.2} s ({channels} channels); click to first posts {:.2} s", loaded.as_secs_f64(), clicked.elapsed().as_secs_f64());
    }

    /// A break says the stream is down; anything heard from core after (an event, a frame, a reconnect's gap) says
    /// it's back.
    #[test]
    fn the_stream_is_down_after_a_break_and_back_once_core_is_heard() {
        use pointman_client::Error;
        assert!(stream_down(&Err(Error::Stream("core closed the connection".into()))));
        assert!(stream_down(&Err(Error::Network("connection refused".into()))));
        assert!(stream_down(&Err(Error::Refused("core closed the stream (4401)".into()))));
        assert!(!stream_down(&Err(Error::Gap("evt_1".into()))), "reconnected, behind");
        assert!(!stream_down(&Ok(Heard::Event(Default::default()))));
        assert!(!stream_down(&Ok(Heard::Frame(json!({"term": {}})))));
    }

    /// The footer's board is the address it was opened on, and its live updates are off once the stream can't reach
    /// core (the board would say "live updates unavailable" for ever otherwise, or never).
    #[test]
    fn the_connection_is_the_boards_address_and_not_live_while_its_stream_cant_reach_core() {
        let b = board();
        assert_eq!(b.connection().board, "http://127.0.0.1:9");
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while b.connection().live {
            assert!(std::time::Instant::now() < end, "still live with no core");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    // dd-panes
    /// An agent's shell pane (open_pane(shell=…)): opened at once, signed by this Mac's device after the machine's key
    /// is confirmed, with the agent let type for an hour, the driver signed and the pane's ref sent; once per pane; its
    /// terminal kept by the pane for its panel.
    #[test]
    fn an_agents_shell_opens_once_signed_with_its_driver_and_its_pane_ref() {
        let key = DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new()));
        let fp = key.fingerprint().unwrap();
        let (url, seen) = core_with_device(fp.clone(), "STATE_JOINED");
        let mut b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        let spec = json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~/vel29", "driver": "velocity"},
                          "ref": "Rk3x9QpLm2Ab", "opened_by": "velocity"});
        let spec = spec.as_object().unwrap();
        assert_eq!(b.open_agent_shell(spec), Err(next_board::APPROVE.to_string()), "not before the device is in");
        b.register_device(key, "tok", mark("agent-shell"));
        wait_for("the device's state", || b.device_state() == Some(DeviceState::In));
        let before = next_board::unix_now();
        assert_eq!(b.open_agent_shell(spec), Ok(()));
        wait_for("the key check", || b.key_check().is_some());
        b.answer_key_check(true);
        wait_for("its terminal", || b.agent_shell(spec).as_deref() == Some("term_9"));
        assert!(b.holds_terminal("term_9"));
        let asked = seen.lock().unwrap().clone();
        let opens: Vec<&Value> = asked.iter().filter(|(m, p, _)| m == "POST" && p.ends_with("/terminals")).map(|(_, _, r)| r).collect();
        assert_eq!(opens.len(), 1);
        let req = opens[0];
        assert_eq!((req["kind"].as_str(), req["folder"].as_str(), req["paneRef"].as_str()), (Some("KIND_SHELL"), Some("~/vel29"), Some("Rk3x9QpLm2Ab")));
        assert_eq!((req["driver"]["name"].as_str(), req["driverMode"].as_str()), (Some("velocity"), Some("DRIVER_MODE_TYPE")));
        let p: Value = serde_json::from_str(req["signed"]["payload"].as_str().unwrap()).unwrap();
        assert_eq!((p["driver"].as_str(), p["driver_mode"].as_str()), (Some("velocity"), Some("type")), "who may type is signed");
        let until = p["driver_until"].as_i64().unwrap();
        assert!((before + 3590..=next_board::unix_now() + 3600).contains(&until), "an hour: {until}");
        assert_eq!(req["driverUntil"].as_str(), Some(next_board::controlled::rfc3339(until).as_str()));
        assert!(p.get("pane_ref").is_none() && p.get("paneRef").is_none(), "the ref isn't signed");
        // a shell nobody asked to type in isn't the app's to open by itself
        let mine = json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4"}});
        assert!(b.open_agent_shell(mine.as_object().unwrap()).is_err());
    }

    /// The same agent's shell pane again (a layout read twice, its panel drawn again): nothing more opens.
    #[test]
    fn an_agents_shell_pane_opens_once() {
        let key = DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new()));
        let (url, seen) = core_with_device(key.fingerprint().unwrap(), "STATE_JOINED");
        let mut b = LiveBoard::open(&url, "tok").with_trust(MachineTrust::in_memory());
        b.register_device(key, "tok", mark("agent-shell-once"));
        wait_for("the device's state", || b.device_state() == Some(DeviceState::In));
        let spec = json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "driver": "velocity"}, "ref": "Rk3x9QpLm2Ab"});
        let spec = spec.as_object().unwrap();
        assert_eq!(b.open_agent_shell(spec), Ok(()));
        wait_for("the key check", || b.key_check().is_some());
        b.answer_key_check(true);
        wait_for("its terminal", || b.agent_shell(spec).is_some());
        assert_eq!(b.open_agent_shell(spec), Ok(()));
        assert_eq!(b.open_agent_shell(spec), Ok(()));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(seen.lock().unwrap().iter().filter(|(m, p, _)| m == "POST" && p.ends_with("/terminals")).count(), 1);
    }

    /// Your "Let agents arrange my panes" as this Mac reads your settings: unset is on, as core reads it.
    #[test]
    fn agents_may_arrange_unless_your_settings_say_no() {
        let (url, _) = next_device::stand_in::core(|_, path, _| match path.split('?').next().unwrap() {
            "/v1/me" => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            "/v1/me/config" => (200, json!({"config": {"version": 1, "values": {}}})),
            _ => (200, json!({})),
        });
        let b = LiveBoard::open(&url, "tok");
        wait_for("the first load", || b.loaded());
        assert!(b.panes_agents(), "unset is on");
        b.shared.state.lock().unwrap().config.as_mut().unwrap().values.insert("app.panes.agents".into(), json!(false));
        assert!(!b.panes_agents());
    }

    #[test]
    fn a_scratch_only_board_opens_no_agents_shell() {
        let key = DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new()));
        let (url, seen) = core_with_device(key.fingerprint().unwrap(), "STATE_JOINED");
        let w = Writes::Thread("ch_43983".into());
        let mut b = LiveBoard::with_client(pointman_client::Client::new(&url, "tok").with_writes(w.clone())).with_writes(w).with_trust(MachineTrust::in_memory());
        b.register_device(key, "tok", mark("agent-shell-scratch"));
        let spec = json!({"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "driver": "velocity"}, "ref": "Rk3x9QpLm2Ab"});
        assert!(b.open_agent_shell(spec.as_object().unwrap()).unwrap_err().contains("ch_43983"));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!seen.lock().unwrap().iter().any(|(m, p, _)| m == "POST" && p.ends_with("/terminals")));
    }

    /// VEL-146: Open a terminal's state from its two lists: the first that failed, else Loading until both are in.
    #[test]
    fn open_a_terminals_state_is_both_lists() {
        let failed = ListLoad::Failed { why: "busy".into(), offline: false };
        let offline = ListLoad::Failed { why: "unreachable".into(), offline: true };
        assert_eq!(both_loads(None, None), ListLoad::Loading);
        assert_eq!(both_loads(Some(&ListLoad::Loaded), None), ListLoad::Loading);
        assert_eq!(both_loads(Some(&ListLoad::Loaded), Some(&ListLoad::Loaded)), ListLoad::Loaded);
        assert_eq!(both_loads(Some(&failed), Some(&ListLoad::Loaded)), failed);
        assert_eq!(both_loads(None, Some(&offline)), offline);
    }
}
