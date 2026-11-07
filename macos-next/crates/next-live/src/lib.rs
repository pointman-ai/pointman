//! `LiveBoard`: the app's `Board` over a real board. Every `Board` method is sync and cheap, so they read a cache;
//! two plain threads keep it: one loads what the app asks for (channels, a channel's threads, a thread's posts, a
//! project's tasks…) through `pointman_client::Client::call`, the other follows `Client::events` and applies what
//! happens. `refresh()` reloads everything. `version()` goes up with each change, for a view to see that it should
//! draw again. Nothing here needs tokio: the client does its own I/O on its own runtime, and its futures are
//! `futures::executor::block_on`'d on these two threads.

pub mod open;
pub mod terminal;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use next_board::{Board, Channel, Counts, Group, Pane, Post, Project, Task, TerminalStream, Thread, pb};
use next_device::DeviceKey;
use next_device::trust::MachineTrust;
use pointman_client::{Client, Heard, Upstream};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// What the loader is asked for. A set, so asking twice is once.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Everything,
    Lists,
    Threads(String),
    Posts(String),
    Tasks(String),
    Attention,
    Read(String),
    Stop,
}

#[derive(Default)]
struct State {
    me: String,
    me_id: String,
    channels: Vec<Channel>,
    projects: Vec<Project>,
    panes: Vec<Pane>,
    /// channel id -> its threads
    threads: HashMap<String, Vec<Thread>>,
    posts: HashMap<String, Vec<Post>>,
    tasks: HashMap<String, Vec<Task>>,
    /// thread ids, as the inbox and Needs you list them
    inbox: Vec<String>,
    needs_you: Vec<String>,
    /// Threads asked for from outside the cached channels (an inbox's thread of a channel not loaded yet).
    extra: HashMap<String, Thread>,
    loaded: bool,
    error: Option<String>,
    asked: BTreeSet<Want>,
}

struct Shared {
    state: Mutex<State>,
    version: AtomicU64,
    stopped: AtomicBool,
    wants: Mutex<Sender<Want>>,
    /// the terminals opened from here, by id
    terminals: Mutex<HashMap<String, Live>>,
    /// frames for a terminal not known here yet: one just opened whose first frames beat CreateTerminal's answer
    early: Mutex<HashMap<String, Vec<Value>>>,
    /// why this Mac's device key isn't on the board, for the app to show
    device: Mutex<Option<String>>,
}

/// A terminal opened from here: its key, and its frames until a pane takes its stream.
struct Live {
    key: Zeroizing<[u8; 32]>,
    pending: Vec<Value>,
    /// the pane's: where its frames go, once it's taken the stream
    route: Option<Sender<Value>>,
    /// its stream was given: it's given once, since its frames are read in turn from the first
    given: bool,
}

/// What's kept of a terminal's frames before a pane takes them, and of terminals not known here yet.
const MOST_PENDING: usize = 1024;
const MOST_EARLY: usize = 16;

impl Shared {
    fn changed(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    fn want(&self, w: Want) {
        let _ = self.wants.lock().unwrap().send(w);
    }

    /// Asks once while it's pending: the cache says what's been asked for and not yet loaded.
    fn want_once(&self, w: Want) {
        if self.state.lock().unwrap().asked.insert(w.clone()) {
            self.want(w);
        }
    }
}

pub struct LiveBoard {
    shared: Arc<Shared>,
    client: Client,
    /// where terminals' frames go up the stream
    up: Upstream,
}

fn ws(id: &str) -> Value {
    json!({"id": id})
}

/// `{"id": …}` for an id (`thr_1`), `{"name": …}` for a name or key (`VEL`).
fn reference(text: &str, prefix: &str) -> Value {
    if text.starts_with(prefix) { json!({"id": text}) } else { json!({"name": text}) }
}

fn secs(t: &pb::Thread) -> i64 {
    t.last_post_at.as_option().map_or(0, |t| t.seconds)
}

impl LiveBoard {
    /// A board at `server` (`https://…`) with `token`. Returns at once; the data arrives behind it.
    pub fn open(server: &str, token: &str) -> LiveBoard {
        LiveBoard::with_client(Client::new(server, token))
    }

    pub fn with_client(client: Client) -> LiveBoard {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            version: AtomicU64::new(1),
            stopped: AtomicBool::new(false),
            wants: Mutex::new(tx),
            terminals: Mutex::default(),
            early: Mutex::default(),
            device: Mutex::new(None),
        });
        shared.want(Want::Everything);
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new().name("live-loader".into()).spawn(move || load_loop(s, c, rx)).unwrap();
        let (events, up) = client.stream(None);
        let s = shared.clone();
        std::thread::Builder::new().name("live-events".into()).spawn(move || follow_events(s, events)).unwrap();
        LiveBoard { shared, client, up }
    }

    /// At launch: this Mac's device key, made if there's none, and core told its public half once per key and sign-in
    /// (`token`, this board's), as the Mac app does. What went wrong stays in `device_problem()`, for the app to show.
    pub fn register_device(&self, key: DeviceKey, token: &str, mark: std::path::PathBuf) {
        let (shared, client, token) = (self.shared.clone(), self.client.clone(), token.to_string());
        std::thread::Builder::new()
            .name("live-device".into())
            .spawn(move || {
                let label = next_device::registration::label();
                let problem = next_device::registration::ensure(&client, &key, &token, &label, &mark).err();
                if let Some(why) = &problem {
                    eprintln!("pointman-next: this Mac's device key: {why}");
                }
                *shared.device.lock().unwrap() = problem;
                shared.changed();
            })
            .unwrap();
    }

    /// Opens a terminal signed by `device` (open::open): its key sealed to the machine's key once the person has
    /// confirmed it (`confirm(machine, fingerprint)`), its frames then by `terminal_stream(id)`. The terminal's id, or
    /// why it didn't open.
    pub fn open_terminal(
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
        self.keep_opened(&opened.id, opened.key);
        Ok(opened.id)
    }

    /// A terminal just opened from here: its key kept, with the frames that came for it before its answer did.
    fn keep_opened(&self, id: &str, key: Zeroizing<[u8; 32]>) {
        let pending = self.shared.early.lock().unwrap().remove(id).unwrap_or_default();
        self.shared.terminals.lock().unwrap().insert(id.to_string(), Live { key, pending, route: None, given: false });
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
    }
}

// ---------------------------------------------------------------- the loader

fn call<T: serde::de::DeserializeOwned>(client: &Client, method: &str, req: Value) -> Result<T, String> {
    futures::executor::block_on(client.call::<Value, T>(method, &req)).map_err(|e| e.to_string())
}

fn load_loop(shared: Arc<Shared>, client: Client, rx: Receiver<Want>) {
    loop {
        let Ok(first) = rx.recv() else { return };
        // what comes together is done together (an event storm is one reload)
        let mut batch = BTreeSet::from([first]);
        while let Ok(more) = rx.recv_timeout(Duration::from_millis(150)) {
            batch.insert(more);
        }
        if batch.contains(&Want::Stop) || shared.stopped.load(Ordering::Relaxed) {
            return;
        }
        for want in batch {
            let result = serve(&shared, &client, &want);
            let mut st = shared.state.lock().unwrap();
            st.asked.remove(&want);
            match result {
                Ok(()) => st.error = None,
                Err(e) => st.error = Some(e),
            }
            shared.changed();
        }
    }
}

fn serve(shared: &Shared, client: &Client, want: &Want) -> Result<(), String> {
    match want {
        Want::Everything => {
            let me: pb::GetMeResponse = call(client, "GetMe", json!({}))?;
            {
                let mut st = shared.state.lock().unwrap();
                st.me = if me.me.handle.is_empty() { me.me.name.clone() } else { me.me.handle.clone() };
                st.me_id = me.me.id.clone();
            }
            lists(shared, client)?;
            let ids: Vec<String> = shared.state.lock().unwrap().channels.iter().map(|c| c.id.clone()).collect();
            for id in ids {
                threads(shared, client, &id)?;
            }
            attention(shared, client)?;
            // what a view asked for before this
            let (posts, tasks): (Vec<String>, Vec<String>) = {
                let st = shared.state.lock().unwrap();
                (st.posts.keys().cloned().collect(), st.tasks.keys().cloned().collect())
            };
            for t in posts {
                posts_of(shared, client, &t)?;
            }
            for p in tasks {
                tasks_of(shared, client, &p)?;
            }
            shared.state.lock().unwrap().loaded = true;
            Ok(())
        }
        Want::Lists => lists(shared, client),
        Want::Threads(c) => threads(shared, client, c),
        Want::Posts(t) => posts_of(shared, client, t),
        Want::Tasks(p) => tasks_of(shared, client, p),
        Want::Attention => attention(shared, client),
        Want::Read(t) => {
            let _: Value = call(client, "UpdateThreadReadState", json!({"thread": ws(t)}))?;
            Ok(())
        }
        Want::Stop => Ok(()),
    }
}

fn lists(shared: &Shared, client: &Client) -> Result<(), String> {
    let mut channels: pb::ListChannelsResponse = call(client, "ListChannels", json!({"page": {"limit": 200}}))?;
    let projects: pb::ListProjectsResponse = call(client, "ListProjects", json!({}))?;
    let panes: pb::ListPanesResponse = call(client, "ListPanes", json!({"page": {"limit": 100}})).unwrap_or_default();
    channels.channels.sort_by_key(|c| std::cmp::Reverse(c.last_post_at.as_option().map_or(0, |t| t.seconds)));
    let mut st = shared.state.lock().unwrap();
    st.channels = channels.channels;
    st.projects = projects.projects;
    st.panes = panes.panes;
    Ok(())
}

fn threads(shared: &Shared, client: &Client, channel: &str) -> Result<(), String> {
    let mut got: pb::ListThreadsResponse =
        call(client, "ListThreads", json!({"channel": ws(channel), "page": {"limit": 200}}))?;
    got.threads.sort_by_key(|t| std::cmp::Reverse(secs(t)));
    shared.state.lock().unwrap().threads.insert(channel.to_string(), got.threads);
    Ok(())
}

fn posts_of(shared: &Shared, client: &Client, thread: &str) -> Result<(), String> {
    let mut all: Vec<Post> = vec![];
    let mut after: Option<String> = None;
    // oldest first, every page (a thread of a thousand posts is five calls)
    for _ in 0..50 {
        let mut page = json!({"limit": 200});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let got: pb::ListPostsResponse =
            call(client, "ListPosts", json!({"thread": ws(thread), "order": "ORDER_OLDEST", "page": page}))?;
        all.extend(got.posts);
        match got.page.next.clone() {
            Some(n) if !n.is_empty() => after = Some(n),
            _ => break,
        }
    }
    shared.state.lock().unwrap().posts.insert(thread.to_string(), all);
    Ok(())
}

fn tasks_of(shared: &Shared, client: &Client, project: &str) -> Result<(), String> {
    let got: pb::ListTasksResponse =
        call(client, "ListTasks", json!({"project": reference(project, "project_"), "page": {"limit": 200}}))?;
    shared.state.lock().unwrap().tasks.insert(project.to_string(), got.tasks);
    Ok(())
}

/// The inbox's and Needs you's threads, in their order, and a thread of theirs the cache hasn't got.
fn attention(shared: &Shared, client: &Client) -> Result<(), String> {
    let inbox: pb::ListInboxResponse = call(client, "ListInbox", json!({"page": {"limit": 100}}))?;
    let needs: pb::ListNeedsYouResponse = call(client, "ListNeedsYou", json!({}))?;
    let ids = |posts: Vec<&Post>| -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for p in posts {
            if !p.thread.id.is_empty() && !out.contains(&p.thread.id) {
                out.push(p.thread.id.clone());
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
    for id in missing {
        if let Ok(t) = call::<pb::GetThreadResponse>(client, "GetThread", json!({"thread": ws(&id)})) {
            if let Some(t) = t.thread.into_option() {
                shared.state.lock().unwrap().extra.insert(id, t);
            }
        }
    }
    let mut st = shared.state.lock().unwrap();
    st.inbox = inbox_ids;
    st.needs_you = needs_ids;
    Ok(())
}

fn find<'a>(st: &'a State, id: &str) -> Option<&'a Thread> {
    st.threads.values().flatten().find(|t| t.id == id).or_else(|| st.extra.get(id))
}

// ---------------------------------------------------------------- the events

fn follow_events(
    shared: Arc<Shared>,
    events: impl futures::Stream<Item = Result<Heard, pointman_client::Error>> + Send + 'static,
) {
    let mut events = Box::pin(events);
    while let Some(item) = futures::executor::block_on(events.next()) {
        if shared.stopped.load(Ordering::Relaxed) {
            return;
        }
        match item {
            Ok(Heard::Event(event)) => apply(&shared, event),
            Ok(Heard::Frame(frame)) => route(&shared, frame),
            // behind, or reconnected: what's cached may be stale
            Err(pointman_client::Error::Gap(_)) => shared.want(Want::Everything),
            Err(pointman_client::Error::Refused(m)) => {
                shared.state.lock().unwrap().error = Some(m);
                shared.changed();
                return;
            }
            Err(e) => {
                shared.state.lock().unwrap().error = Some(e.to_string());
                shared.changed();
                shared.want(Want::Lists); // (the next success clears it, and what was missed comes with it)
            }
        }
    }
}

/// A terminal's frame to the pane showing it, or kept until one does; a frame for a terminal not known here yet is kept a
/// little while (one just opened, its answer still on the way).
fn route(shared: &Shared, frame: Value) {
    let Some(id) = terminal::frame_terminal(&frame).map(str::to_string) else { return };
    let mut terminals = shared.terminals.lock().unwrap();
    let Some(live) = terminals.get_mut(&id) else {
        let mut early = shared.early.lock().unwrap();
        if early.len() < MOST_EARLY || early.contains_key(&id) {
            let kept = early.entry(id).or_default();
            if kept.len() < MOST_PENDING {
                kept.push(frame);
            }
        }
        return;
    };
    match &live.route {
        Some(tx) => {
            if tx.send(frame).is_err() {
                live.route = None; // its pane went
            }
        }
        None if !live.given && live.pending.len() < MOST_PENDING => live.pending.push(frame),
        None => {}
    }
}

fn apply(shared: &Shared, event: pb::Event) {
    use pb::event::Payload as P;
    let thread = event.thread.as_option().map(|t| t.id.clone()).unwrap_or_default();
    let channel = event.channel.as_option().map(|c| c.id.clone()).unwrap_or_default();
    match event.payload {
        Some(P::PostCreated(p)) => {
            if let Some(post) = p.post.into_option() {
                let mut st = shared.state.lock().unwrap();
                if let Some(list) = st.posts.get_mut(&post.thread.id) {
                    if !list.iter().any(|x| x.id == post.id) {
                        list.push(post);
                    }
                }
            }
            shared.changed();
            // the threads' counts and order, the channels' badges, the inbox
            if !channel.is_empty() {
                shared.want(Want::Threads(channel));
            }
            shared.want(Want::Lists);
            shared.want(Want::Attention);
        }
        Some(P::PostEdited(p)) => {
            if let Some(post) = p.post.into_option() {
                let mut st = shared.state.lock().unwrap();
                if let Some(slot) =
                    st.posts.get_mut(&post.thread.id).and_then(|l| l.iter_mut().find(|x| x.id == post.id))
                {
                    *slot = post;
                }
            }
            shared.changed();
        }
        Some(P::PostDeleted(_)) => {
            if !thread.is_empty() && shared.state.lock().unwrap().posts.contains_key(&thread) {
                shared.want(Want::Posts(thread));
            }
        }
        Some(P::ThreadCreated(_)) | Some(P::ThreadRead(_)) | Some(P::ThreadStatus(_)) => {
            if !channel.is_empty() {
                shared.want(Want::Threads(channel));
            }
            shared.want(Want::Lists);
            shared.want(Want::Attention);
        }
        Some(
            P::ChannelUpdated(_) | P::ChannelDeleted(_) | P::ChannelRestored(_) | P::ProjectUpdated(_) | P::ProjectArchived(_),
        ) => shared.want(Want::Lists),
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

    fn me(&self) -> String {
        self.shared.state.lock().unwrap().me.clone()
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

    /// Core keeps no channel groups for the API yet: every channel is in none, listed in its order.
    fn groups(&self) -> Vec<Group> {
        vec![]
    }

    fn threads(&self, channel: &str) -> Vec<Thread> {
        let st = self.shared.state.lock().unwrap();
        match st.threads.get(channel) {
            Some(t) => t.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::Threads(channel.to_string()));
                vec![]
            }
        }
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

    /// A terminal opened from here (`open_terminal`): its frames, opened in turn under its key, and what's typed sent
    /// sealed and tagged, as a signed terminal's are. Given once: its frames are read in turn from its first, so a second
    /// reader would start out of step. None for one opened elsewhere, whose key this Mac doesn't hold.
    fn terminal_stream(&self, id: &str) -> Option<TerminalStream> {
        let mut terminals = self.shared.terminals.lock().unwrap();
        let live = terminals.get_mut(id).filter(|l| !l.given)?;
        let (tx, rx) = channel();
        for f in live.pending.drain(..) {
            let _ = tx.send(f);
        }
        live.route = Some(tx);
        live.given = true;
        let up = self.up.clone();
        let send: terminal::Send = Arc::new(move |f: Value| {
            up.send(&f);
        });
        Some(terminal::stream(id, &live.key, 0, true, rx, send))
    }

    fn device_problem(&self) -> Option<String> {
        self.shared.device.lock().unwrap().clone()
    }

    fn panes(&self) -> Vec<Pane> {
        self.shared.state.lock().unwrap().panes.clone()
    }

    fn posts(&self, thread: &str) -> Vec<Post> {
        let st = self.shared.state.lock().unwrap();
        match st.posts.get(thread) {
            Some(p) => p.clone(),
            None => {
                drop(st);
                self.shared.want_once(Want::Posts(thread.to_string()));
                vec![]
            }
        }
    }

    /// Sends it and waits for core's answer (one round trip): the post as core has it, which joins the thread.
    fn reply(&mut self, thread: &str, text: &str) -> Option<Post> {
        let req = json!({"thread": ws(thread), "blocks": [{"text": {"markdown": text}}]});
        let done: Result<pb::CreatePostResponse, String> = call(&self.client, "CreatePost", req);
        match done {
            Ok(r) if r.post.is_set() => {
                let post = r.post.into_option()?;
                let mut st = self.shared.state.lock().unwrap();
                let list = st.posts.entry(thread.to_string()).or_default();
                // (its event may have come first)
                if !list.iter().any(|p| p.id == post.id) {
                    list.push(post.clone());
                }
                drop(st);
                self.shared.changed();
                self.shared.want(Want::Lists);
                Some(post)
            }
            Ok(r) => {
                self.shared.state.lock().unwrap().error = Some(r.refused.unwrap_or_else(|| "core refused the post".into()));
                self.shared.changed();
                None
            }
            Err(e) => {
                self.shared.state.lock().unwrap().error = Some(e);
                self.shared.changed();
                None
            }
        }
    }

    /// Zeroes its counts here at once, and tells core.
    fn read(&mut self, thread: &str) {
        {
            let mut st = self.shared.state.lock().unwrap();
            let (mut unread, mut mentions, mut channel) = (0, 0, String::new());
            for (c, list) in st.threads.iter_mut() {
                for t in list.iter_mut().filter(|t| t.id == thread) {
                    (unread, mentions, channel) = (t.unread, t.mentions, c.clone());
                    t.unread = 0;
                    t.mentions = 0;
                }
            }
            if let Some(t) = st.extra.get_mut(thread) {
                t.unread = 0;
                t.mentions = 0;
            }
            if let Some(ch) = st.channels.iter_mut().find(|c| c.id == channel) {
                ch.unread = (ch.unread - unread.min(ch.unread)).max(0);
                ch.mentions = (ch.mentions - mentions.min(ch.mentions)).max(0);
            }
            st.inbox.retain(|id| id != thread);
            st.needs_you.retain(|id| id != thread);
        }
        self.shared.changed();
        self.shared.want(Want::Read(thread.to_string()));
    }

    fn refresh(&mut self) {
        self.shared.want(Want::Everything);
    }
}

/// The board the app opens: a live one when it knows a server and a token (`POINTMAN_SERVER` and `POINTMAN_TOKEN`),
/// else the fixture.
/// Where the app keeps that core has its device key: beside its settings.
fn device_mark() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Application Support/Pointman Next/device-registered")
}

pub fn open_from_env() -> next_board::SharedBoard {
    match (std::env::var("POINTMAN_SERVER"), std::env::var("POINTMAN_TOKEN")) {
        (Ok(server), Ok(token)) if !server.is_empty() && !token.is_empty() => {
            let board = LiveBoard::open(&server, &token);
            match DeviceKey::this_mac() {
                Some(key) => board.register_device(key, &token, device_mark()),
                None => *board.shared.device.lock().unwrap() = Some(next_device::Problem::NoEnclave.to_string()),
            }
            std::rc::Rc::new(std::cell::RefCell::new(board))
        }
        _ => next_board::fixture(),
    }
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
        let s = b.terminal_stream("term_7").expect("opened here");
        assert!(b.terminal_stream("term_7").is_none(), "given once: a second reader would start out of step");
        let mut screen = vec![];
        let mut code = None;
        while let Ok(f) = s.frames.recv_timeout(Duration::from_secs(5)) {
            match f {
                TermFrame::Bytes(bytes) => screen.extend(bytes),
                TermFrame::Closed(c) => {
                    code = Some(c);
                    break;
                }
            }
        }
        let screen = String::from_utf8(screen).unwrap();
        assert!(screen.starts_with("\x1b[2J\x1b[H\x1b[1m> \x1b[0mVEL-47\r\n") && screen.ends_with("\x1b[0m Done\r\n"), "{screen:?}");
        assert_eq!(screen.matches("Read(lib.rs)").count(), 1, "the frame sent twice shows once");
        assert_eq!(code, Some(0));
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

    #[test]
    fn a_device_key_core_refused_is_the_boards_to_show() {
        let b = board();
        assert_eq!(b.device_problem(), None);
        let v = b.version();
        // core isn't there: the registration fails, and says so
        b.register_device(DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new())), "tok",
                          std::env::temp_dir().join(format!("next-live-{}-device-registered", std::process::id())));
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while b.device_problem().is_none() {
            assert!(std::time::Instant::now() < end, "no word on the device key");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(b.device_problem().unwrap().starts_with("Core didn't take this device's key:"), "{:?}", b.device_problem());
        assert!(b.version() > v, "the view draws again to show it");
    }
}
