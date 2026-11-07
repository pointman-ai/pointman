//! `LiveBoard`: the app's `Board` over a real board. Every `Board` method is sync and cheap, so they read a cache;
//! two plain threads keep it: one loads what the app asks for (channels, a channel's threads, a thread's posts, a
//! project's tasks…) through `pointman_client::Client::call`, the other follows `Client::events` and applies what
//! happens. `refresh()` reloads everything. `version()` goes up with each change, for a view to see that it should
//! draw again. Nothing here needs tokio: the client does its own I/O on its own runtime, and its futures are
//! `futures::executor::block_on`'d on these two threads.

pub mod terminal;

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use next_board::{Board, Channel, Counts, Group, Pane, Post, Project, Task, Thread, pb};
use pointman_client::Client;
use serde_json::{Value, json};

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
}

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
}

fn ws(id: &str) -> Value {
    json!({"id": id})
}

/// RunCommand's request: the command's name, the rest of the line, and the thread it was typed in.
fn run_command_request(command: &str, args: &str, thread: Option<&str>) -> Value {
    let mut req = json!({"command": command, "args": args});
    if let Some(t) = thread {
        req["thread"] = ws(t);
    }
    req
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
        });
        shared.want(Want::Everything);
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new().name("live-loader".into()).spawn(move || load_loop(s, c, rx)).unwrap();
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new().name("live-events".into()).spawn(move || follow_events(s, c)).unwrap();
        LiveBoard { shared, client }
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

fn follow_events(shared: Arc<Shared>, client: Client) {
    let mut events = Box::pin(client.events(None));
    while let Some(item) = futures::executor::block_on(events.next()) {
        if shared.stopped.load(Ordering::Relaxed) {
            return;
        }
        match item {
            Ok(event) => apply(&shared, event),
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

    /// Runs a slash command on core (RunCommand) and answers its reply, for you only. Core's refusal comes back as the
    /// error, so the text stays in the box to fix.
    fn run_command(&mut self, command: &str, args: &str, thread: Option<&str>) -> Result<String, next_board::SendError> {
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
pub fn open_from_env() -> next_board::SharedBoard {
    match (std::env::var("POINTMAN_SERVER"), std::env::var("POINTMAN_TOKEN")) {
        (Ok(server), Ok(token)) if !server.is_empty() && !token.is_empty() => {
            std::rc::Rc::new(std::cell::RefCell::new(LiveBoard::open(&server, &token)))
        }
        _ => next_board::fixture(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_goes_to_core_with_its_thread() {
        assert_eq!(
            run_command_request("token", "create ci", Some("thr_28818")),
            json!({"command": "token", "args": "create ci", "thread": {"id": "thr_28818"}})
        );
        assert_eq!(run_command_request("member", "", None), json!({"command": "member", "args": ""}));
    }
}
