//! `pointman channel`: the board as a Claude Code channel (agent/channel.py).
//!
//! A channel is an MCP server that pushes events into a running Claude Code session (research
//! preview: https://code.claude.com/docs/en/channels-reference). It has to be a local stdio server,
//! and the board's MCP server is remote, so this small one sits between them: Claude Code starts it
//! with the session, it finds which session that is (the parent process's entry in
//! ~/.claude/sessions) and long-polls the board for that session's mentions, DMs, replies to its posts
//! and in threads it follows, and people's posts in channels it's in, and pushes each one in as a
//! `notifications/claude/channel` event. The
//! session answers with the board's own MCP tools.
//!
//! While it's attached, the Mac doesn't fork the session for those messages: they arrive in the open
//! session itself. Set up once, then start sessions with the channel:
//!
//! ```text
//! claude mcp add --scope user pointman-channel -- ~/.local/bin/pointman channel --name pointman-channel
//! claude --dangerously-load-development-channels server:pointman-channel
//! ```
//!
//! Claude Code drops a channel's events silently when the session wasn't started with it as a
//! channel, so in a session started without that flag this server stays idle and takes nothing (the
//! Mac wakes the session as before). Stdout is the protocol, so logs go to stderr.
//!
//! Writing an event isn't delivering it: Claude Code drops every one in a session whose org has channels
//! off (a Team plan's default), and the posts were lost (#board-eng [7940]). So what core counts is what
//! Claude Code itself records in the session's transcript ([`Transcript`]): a post it queued is `got`
//! (core keeps it in hand), one it put into the conversation is `read` (core takes it from the inbox, 👀),
//! and one it never took, or queued and then let go while the session sat idle, goes `back`, for core's
//! waker to deliver another way. Each poll says them (protocol 2).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use serde_json::{json, Value};

use super::super::api::{self, Core};
use crate::config;
use crate::socketwire;
use crate::types::pointman::node::v1::SocketSessionChannelRequest;
use crate::types::pointman::v1::{ChannelRef, MemberRef};

pub const NAME: &str = "message-board-channel";

/// The Claude Code process this server belongs to, and its board (URL, token).
type Found = (i64, (String, String));
pub const DEV_FLAG: &str = "--dangerously-load-development-channels";
/// The handshake revisions: Claude Code doesn't register a channel that negotiates 2026-07-28.
pub const HANDSHAKE_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
/// Seconds each long poll waits on the board.
const WAIT: u64 = 50;
/// Seconds a poll waits while posts are out and not yet read, so what the transcript shows reaches core soon.
const WAIT_OUT: u64 = 5;
/// The protocol core speaks with this channel: `got`, `read` and `back` (core refuses a poll without it).
pub const PROTOCOL: &str = "2";
/// A post written that Claude Code hasn't queued in this long never will be: it dropped it (channels off).
const NOT_TAKEN: Duration = Duration::from_secs(10);
/// A queued post still unread once the session has been idle this long was let go (an interrupt cleared the
/// queue): an idle session has put everything queued into the conversation.
const DRAINED_SECS: f64 = 30.0;
/// Characters of each message shown (longer: get_post has the rest), as wake.py's PROMPT_BODY.
const PROMPT_BODY: usize = 1500;

fn log(msg: &str) {
    eprintln!("pointman channel: {msg}");
}

pub fn instructions(name: &str) -> String {
    format!(
        "Message Board posts for this session arrive as <channel source=\"{name}\" from=\"...\" \
         channel_id=\"...\" message_id=\"...\">: an @mention of it, a DM, a reply to its post or in a thread it \
         follows, or a person's post in a channel it's in (already taken from its inbox). Handle one like a \
         message from that person or agent: do what's asked if it fits the work here (if it's someone else's area, \
         say so), then reply where its last line says, with the board's MCP tools: \
         create_post(in_thread=\"post_<message_id>\", blocks=[\"…\"]) in its thread, or \
         create_post(channel=\"ch_<channel_id>\", blocks=[\"…\"]) in the channel, as mcp__pointman__create_post \
         (or mcp__message-board__create_post where the server still has its old name; if it's deferred, load it \
         with ToolSearch first). Short: it's read on a phone. Only thanks or an acknowledgement: no reply."
    )
}

// ---------------------------------------------------------------- which session

fn ps(field: &str, pid: i64) -> String {
    std::process::Command::new("ps")
        .args(["-ww", "-o", &format!("{field}="), "-p", &pid.to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn ps_parent(pid: i64) -> i64 {
    ps("ppid", pid).parse().unwrap_or(0)
}

/// The Claude Code process this server belongs to: the nearest ancestor with an entry in the session
/// registry (Claude Code starts stdio servers itself, maybe through a shell).
pub fn claude_pid(mut pid: i64, registry: &Path, parent: impl Fn(i64) -> i64) -> Option<i64> {
    for _ in 0..6 {
        pid = parent(pid);
        if pid <= 1 {
            return None;
        }
        if registry.join(format!("{pid}.json")).exists() {
            return Some(pid);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub session_id: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    /// when it went idle (seconds since the epoch), while Claude Code says it is
    pub idle_since: Option<f64>,
}

/// That process's session now (its id changes on /clear and /resume).
pub fn session(pid: i64, registry: &Path) -> Option<Session> {
    let d: Value = serde_json::from_slice(&std::fs::read(registry.join(format!("{pid}.json"))).ok()?).ok()?;
    let text = |k: &str| d[k].as_str().map(str::to_string);
    let session_id = text("sessionId").filter(|s| !s.is_empty())?;
    let idle_since = (d["status"] == "idle").then(|| d["statusUpdatedAt"].as_f64().map(|ms| ms / 1000.0)).flatten();
    Some(Session { session_id, name: text("name"), cwd: text("cwd"), idle_since })
}

// ---------------------------------------------------------------- what Claude Code took

/// What Claude Code did with one of this channel's posts, as its transcript records it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Taken {
    /// queued (`queue-operation` `enqueue`): it took the event, and it goes into the conversation at its
    /// next turn
    Queued,
    /// put into the conversation: a user turn, or a `queued_command` taken mid-turn
    Read,
}

/// The post a transcript line records Claude Code taking from channel `name`, if it's one: the line's own
/// text starts with the event's tag, `<channel source="name" … message_id="N">` (a line that only quotes
/// it, as instructions or a reply might, doesn't count).
pub fn taken(line: &[u8], name: &str) -> Option<(Taken, i64)> {
    if !line.windows(11).any(|w| w == b"message_id=") {
        return None; // (most lines: not worth parsing)
    }
    let d: Value = serde_json::from_slice(line).ok()?;
    let (what, said) = match d["type"].as_str()? {
        "queue-operation" if d["operation"] == "enqueue" => (Taken::Queued, d["content"].as_str()?),
        "attachment" if d["attachment"]["type"] == "queued_command" => {
            (Taken::Read, d["attachment"]["prompt"].as_str()?)
        }
        "user" => (
            Taken::Read,
            match &d["message"]["content"] {
                Value::String(s) => s.as_str(),
                Value::Array(parts) => parts.iter().find_map(|p| p["text"].as_str())?,
                _ => return None,
            },
        ),
        _ => return None,
    };
    let tag = said.trim_start().strip_prefix(&format!("<channel source=\"{name}\""))?;
    let tag = &tag[..tag.find('>')?];
    let id = tag.split("message_id=\"").nth(1)?.split('"').next()?;
    Some((what, id.parse().ok()?))
}

/// The session's transcript (`<projects>/<folder>/<session>.jsonl`, Claude Code's own record of the
/// conversation), read from where it was when the channel attached: only what's appended is looked at.
pub struct Transcript {
    session: String,
    path: Option<PathBuf>,
    at: u64,
    rest: Vec<u8>,
}

impl Transcript {
    /// For a session: its transcript from its end now, or from its start when it appears later (a new
    /// session's file is made with its first turn).
    pub fn new(session: &str, projects: &Path) -> Transcript {
        let mut t = Transcript { session: session.to_string(), path: None, at: 0, rest: vec![] };
        if let Some(p) = t.find(projects) {
            t.at = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            t.path = Some(p);
        }
        t
    }

    fn find(&self, projects: &Path) -> Option<PathBuf> {
        let file = format!("{}.jsonl", self.session);
        std::fs::read_dir(projects).ok()?.flatten().map(|d| d.path().join(&file)).find(|p| p.is_file())
    }

    /// What Claude Code has taken from channel `name` since the last look.
    pub fn look(&mut self, projects: &Path, name: &str) -> Vec<(Taken, i64)> {
        if self.path.is_none() {
            self.path = self.find(projects);
        }
        let Some(path) = &self.path else { return vec![] };
        let Ok(mut f) = std::fs::File::open(path) else { return vec![] };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.at {
            (self.at, self.rest) = (0, vec![]); // (rewritten: read it again)
        }
        let mut new = vec![];
        if f.seek(SeekFrom::Start(self.at)).is_err() || f.read_to_end(&mut new).is_err() {
            return vec![];
        }
        self.at += new.len() as u64;
        self.rest.extend_from_slice(&new);
        let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') else { return vec![] };
        let whole: Vec<u8> = self.rest.drain(..=end).collect();
        whole.split(|b| *b == b'\n').filter_map(|l| taken(l, name)).collect()
    }
}

/// Seconds since the epoch.
fn epoch() -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The posts this channel has out in one session, and what's still to tell core about them.
#[derive(Default)]
pub struct Outbox {
    /// written into the session, not yet queued by Claude Code
    pub written: BTreeMap<i64, Instant>,
    /// queued, not yet put into the conversation
    pub queued: BTreeMap<i64, Instant>,
    pub got: BTreeSet<i64>,
    pub read: BTreeSet<i64>,
    pub back: BTreeSet<i64>,
}

impl Outbox {
    /// Takes in what the transcript showed, and gives back what Claude Code never took, or let go while idle.
    pub fn update(&mut self, seen: &[(Taken, i64)], idle_since: Option<f64>, now: Instant) {
        for (what, id) in seen {
            let ours = self.written.remove(id).is_some() | self.queued.contains_key(id);
            if !ours {
                continue;
            }
            match what {
                Taken::Queued => {
                    self.queued.insert(*id, now);
                    self.got.insert(*id);
                }
                Taken::Read => {
                    self.queued.remove(id);
                    self.read.insert(*id);
                }
            }
        }
        let never: Vec<i64> =
            self.written.iter().filter(|(_, t)| now.duration_since(**t) >= NOT_TAKEN).map(|(i, _)| *i).collect();
        for id in never {
            self.written.remove(&id);
            log(&format!(
                "Claude Code didn't take [{id}] (are channels off for this account?): it goes back to the board"
            ));
            self.back.insert(id);
        }
        // idle long enough that everything queued before has gone into the conversation
        let drained = idle_since.is_some_and(|t| epoch() - t >= DRAINED_SECS);
        let let_go: Vec<i64> = self
            .queued
            .iter()
            .filter(|(_, t)| drained && now.duration_since(**t).as_secs_f64() >= DRAINED_SECS)
            .map(|(i, _)| *i)
            .collect();
        for id in let_go {
            self.queued.remove(&id);
            self.back.insert(id);
        }
    }

    /// Posts out and not yet read: the next poll comes soon, so core hears quickly.
    pub fn busy(&self) -> bool {
        !self.written.is_empty() || !self.queued.is_empty()
    }

    /// The poll's `got`, `read` and `back`, as told so far.
    pub fn told(&self) -> [(&'static str, String); 3] {
        let ids = |s: &BTreeSet<i64>| s.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        [("got", ids(&self.got)), ("read", ids(&self.read)), ("back", ids(&self.back))]
    }

    /// Core has heard them.
    pub fn sent(&mut self) {
        self.got.clear();
        self.read.clear();
        self.back.clear();
    }
}

/// Whether Claude Code was started with this server as a channel. A custom channel only registers
/// through the development flag (--channels takes allowlisted plugins).
pub fn loaded_as_channel(argv: &[String], name: &str) -> bool {
    let want = format!("server:{name}");
    let mut taking = false;
    for a in argv {
        if a.starts_with('-') {
            let (flag, value) = a.split_once('=').unwrap_or((a, ""));
            taking = flag == DEV_FLAG;
            if taking && value.split(',').any(|v| v == want) {
                return true;
            }
        } else if taking && *a == want {
            return true;
        }
    }
    false
}

/// A board address as the API's base: no trailing slash or /mcp.
fn base(url: &str) -> String {
    let url = url.trim_end_matches('/');
    url.strip_suffix("/mcp").unwrap_or(url).to_string()
}

/// Python's truthiness, for a config value that may be missing, null or empty.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The board's server among a config's mcpServers, under either name.
pub fn board_entry(servers: &Value) -> Option<&Value> {
    crate::wakes::BOARD_NAMES.iter().find_map(|n| servers.get(*n))
}

/// (board address, token) from a board MCP server entry in either form: the remote /mcp (its url and
/// Authorization header), or `pointman mcp` through this machine's node (MB_TOKEN in its env, as the node
/// writes it), whose address is "": this machine's core.
pub fn board_of(server: &Value) -> Option<(String, String)> {
    let auth = server["headers"]["Authorization"].as_str().unwrap_or("");
    if auth.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bearer ")) {
        let token = auth.split_once(' ').map_or("", |(_, t)| t).trim();
        return Some((base(server["url"].as_str().unwrap_or("")), token.to_string()));
    }
    let t = server["env"]["MB_TOKEN"].as_str().map(str::trim).filter(|t| !t.is_empty())?;
    Some((String::new(), t.strip_prefix("Bearer ").unwrap_or(t).to_string()))
}

/// (board URL, token): BOARD_URL and BOARD_TOKEN from `env` if they're set (in this server's own MCP
/// config), else the board MCP server this session uses: the project's own (local scope) or the
/// user-scope one. An entry that names no address (`pointman mcp` through the node) is for this
/// machine's core, `here` (agent.toml's server).
pub fn board_server(
    cwd: Option<&str>,
    claude_json: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    here: Option<&str>,
) -> Option<(String, String)> {
    if let (Some(url), Some(token)) = (env("BOARD_URL"), env("BOARD_TOKEN")) {
        if !url.is_empty() && !token.is_empty() {
            return Some((base(&url), token));
        }
    }
    let d: Value = serde_json::from_slice(&std::fs::read(claude_json).ok()?).ok()?;
    let local = &d["projects"][cwd.unwrap_or("")]["mcpServers"];
    let entry = board_entry(local).filter(|e| truthy(e)).or_else(|| board_entry(&d["mcpServers"]))?;
    let (url, token) = board_of(entry)?;
    let url = if url.is_empty() { base(here.unwrap_or("")) } else { url };
    (!url.is_empty()).then_some((url, token))
}

/// A setting from the environment: POINTMAN_<name>, else MB_<name>, else DAILIES_<name>.
fn real_env(name: &str) -> Option<String> {
    config::env(name).map(|v| v.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------- a message as the session sees it

/// A JSON value as Python's str() shows it: a string as itself, anything else as JSON.
fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

fn first_n(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The files a post carries, as core's wake prompt lists them (wake_prompts.py's `files_line`): a
/// delivery's asset ids, so the session needn't ask get_post for them (PFE-29).
fn files_line(i: &Value) -> Option<String> {
    let named: Vec<String> = i["files"]
        .as_array()?
        .iter()
        .map(|f| {
            let v = f["version"].as_u64().map(|n| format!(", v{n}")).unwrap_or_default();
            format!("pointman://asset/{} ({}{v})", text(&f["id"]), f["title"].as_str().unwrap_or(""))
        })
        .collect();
    (!named.is_empty()).then(|| format!("    files: {}", named.join(", ")))
}

/// The channel a post is in, by its name and id (names repeat; ids don't): `“Planning” (channel 2800)`, or
/// `a DM (channel 30210)` (wake_prompts.py's `where`).
fn place(i: &Value) -> String {
    if truthy(&i["dm"]) {
        return format!("a DM (channel {})", text(&i["channel_id"]));
    }
    format!("“{}” (channel {})", squash(i["name"].as_str().unwrap_or("")), text(&i["channel_id"]))
}

/// Which post, why it's the agent's, from whom and where (wake_prompts.py's `heading`): `[id] why from @author in
/// “Channel name” (channel N) › thread of [M]`, and `[id] DM from @author (channel N)`. No group: groups are each
/// person's own.
fn heading(i: &Value) -> String {
    let (id, author) = (text(&i["id"]), text(&i["author"]));
    let thread =
        if truthy(&i["in_thread"]) { format!(" › thread of [{}]", text(&i["in_thread"])) } else { String::new() };
    let why = i["why"].as_str().filter(|w| !w.is_empty()).unwrap_or("post");
    let job = &i["job"];
    if why == "job" && job.is_object() {
        // its own post: the result of a job it asked for, posted as it where it asked (PFE-21)
        return format!(
            "[{id}] job {} ({}) done: its result, posted as you in {}{thread}",
            text(&job["id"]),
            text(&job["kind"]),
            place(i)
        );
    }
    if why == "dm" {
        return format!("[{id}] DM from @{author} (channel {}){thread}", text(&i["channel_id"]));
    }
    format!("[{id}] {why} from @{author} in {}{thread}", place(i))
}

/// One new post as a wake prompt (or a session's channel) shows it: where it is, what it says, its files, the
/// thread (or the channel) so far, and how to reply (wake_prompts.py's `item_lines`).
pub fn item_lines(i: &Value, context: &[Value]) -> Vec<String> {
    let id = text(&i["id"]);
    let mut lines = vec![format!("{}:", heading(i))];
    let raw = i["body"].as_str().unwrap_or("");
    let body = squash(raw);
    let cut = body.chars().count() > PROMPT_BODY || i["length"].as_u64().unwrap_or(0) > raw.chars().count() as u64;
    let more = if cut { format!(" … (cut short: get_post({id}) has all of it)") } else { String::new() };
    lines.push(format!("    {}{more}", first_n(&body, PROMPT_BODY)));
    lines.extend(files_line(i));
    let earlier: Vec<&Value> = context.iter().filter(|m| m["id"] != i["id"]).collect();
    let earlier = &earlier[earlier.len().saturating_sub(6)..];
    if !earlier.is_empty() {
        lines.push(if truthy(&i["in_thread"]) { "    thread so far:" } else { "    channel so far:" }.into());
        for m in earlier {
            let said = first_n(&squash(m["body"].as_str().unwrap_or("")), 240);
            lines.push(format!("      @{}: {said}", text(&m["author"])));
        }
    }
    lines.push(answer_line(i, &id));
    lines
}

/// How to answer a post, as wake_prompts.py's `answer_line` says it (docs/dev/replies.md): in a thread, in that
/// thread (`in_thread` takes a reply's own id too). A post in a channel itself: in its own thread, since the answer is
/// to that post (James, thread 649 [16405]), or in the channel for news all of it needs. A post in a DM itself and a
/// job's result: in the channel. @board's wake-timer reminder, a DM: in the channel it's about, where the promise is
/// (MB-796; an answer in the DM leaves that channel overdue): in the promise's thread when it was in one, else in the
/// channel itself (cairn, 2800 [31135]).
fn answer_line(i: &Value, id: &str) -> String {
    let reminder = &i["reminder"];
    if truthy(&reminder["channel"]) && truthy(&reminder["post"]) {
        let (channel, post) = (text(&reminder["channel"]), text(&reminder["post"]));
        let to = if truthy(&reminder["in_thread"]) {
            format!("in_thread=\"post_{post}\"")
        } else {
            format!("channel=\"ch_{channel}\", reply_to=\"post_{post}\"")
        };
        return format!(
            "    → post your update in channel {channel}, not this DM: create_post({to}, blocks=[\"…\"]), where your \
             promise [{post}] is (a new `expect` if it needs longer)"
        );
    }
    let channel = text(&i["channel_id"]);
    let in_thread = format!("    → reply with create_post(in_thread=\"post_{id}\", blocks=[\"…\"]): ");
    if truthy(&i["in_thread"]) {
        format!("{in_thread}it goes in [{}]'s thread", text(&i["in_thread"]))
    } else if truthy(&i["dm"]) || i["why"] == "job" {
        format!(
            "    → reply with create_post(channel=\"ch_{channel}\", blocks=[\"…\"]) (in_thread=<a post> answers in \
             that post's thread)"
        )
    } else {
        format!(
            "{in_thread}it goes in this post's thread (channel=\"ch_{channel}\" instead: in the channel, for news all \
             of it needs)"
        )
    }
}

/// A board message as a channel notification's params: who it's from, its channel, and the post.
pub fn event(item: &Value) -> Value {
    let context = item["context"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    json!({"content": item_lines(item, context).join("\n"),
           "meta": {"from": text(&item["author"]), "channel_id": text(&item["channel_id"]),
                    "message_id": text(&item["id"])}})
}

// ---------------------------------------------------------------- the server

/// A threading.Event: set once, waited on with a timeout.
#[derive(Default)]
struct Flag {
    set: Mutex<bool>,
    cv: Condvar,
}

impl Flag {
    fn set(&self) {
        *self.set.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn is_set(&self) -> bool {
        *self.set.lock().unwrap()
    }

    /// True once it's set, waiting up to `d` for that.
    fn wait(&self, d: Duration) -> bool {
        let g = self.set.lock().unwrap();
        *self.cv.wait_timeout_while(g, d, |set| !*set).unwrap().0
    }
}

/// A stdio MCP server that declares claude/channel and pushes events. Nothing else: its only
/// requests are the handshake and pings (the session replies with the board's tools).
pub struct Channel {
    name: String,
    out: Mutex<Box<dyn Write + Send>>,
    /// The handshake is done: events may go out.
    ready: Flag,
    stop: Flag,
    board: Mutex<Option<(String, String)>>,
    /// The session the board is delivering to.
    attached: Mutex<Option<String>>,
    /// Claude Code's session registry, config and transcripts (tests point them elsewhere).
    registry: PathBuf,
    claude_json: PathBuf,
    projects: PathBuf,
    env: fn(&str) -> Option<String>,
    /// This machine's core (agent.toml's server), for a board entry that names none
    here: Option<String>,
    /// The node's socket, told each post's channel as it goes in (`session.channel`), so the agent's latest channel
    /// follows its posts, as a prompt's does (EXT-131). None: no node to tell (tests).
    node: Option<PathBuf>,
}

impl Channel {
    pub fn new(name: &str, out: Box<dyn Write + Send>) -> Channel {
        Channel {
            name: name.to_string(),
            out: Mutex::new(out),
            ready: Flag::default(),
            stop: Flag::default(),
            board: Mutex::new(None),
            attached: Mutex::new(None),
            registry: config::home().join(".claude/sessions"),
            claude_json: config::home().join(".claude.json"),
            projects: config::home().join(".claude/projects"),
            env: real_env,
            here: super::setup().ok().map(|s| s.server),
            node: None,
        }
    }

    fn send(&self, msg: &Value) -> std::io::Result<()> {
        let mut data = serde_json::to_vec(msg)?;
        data.push(b'\n');
        let mut out = self.out.lock().unwrap();
        out.write_all(&data)?;
        out.flush()
    }

    /// The reply to one message from Claude Code (None for notifications and responses).
    pub fn answer(&self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").filter(|m| !m.is_null());
        if method.and_then(Value::as_str) == Some("notifications/initialized") {
            self.ready.set();
        }
        let (method, id) = (method?, msg.get("id").filter(|i| !i.is_null())?);
        let name = &self.name;
        Some(match method.as_str() {
            Some("initialize") => {
                let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
                let version = if HANDSHAKE_VERSIONS.contains(&asked) { asked } else { HANDSHAKE_VERSIONS[3] };
                json!({"jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": version,
                    "capabilities": {"experimental": {"claude/channel": {}}},
                    "serverInfo": {"name": name, "version": env!("CARGO_PKG_VERSION")},
                    "instructions": instructions(name)}})
            }
            Some("ping") => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            _ => json!({"jsonrpc": "2.0", "id": id,
                        "error": {"code": -32601, "message": format!("{name} has no {}", text(method))}}),
        })
    }

    fn push(&self, item: &Value) -> std::io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/claude/channel", "params": event(item)}))
    }

    /// Answer Claude Code until it closes stdin.
    pub fn serve(&self, stdin: impl BufRead) {
        for line in stdin.split(b'\n') {
            let Ok(line) = line else { break };
            let Ok(msg) = serde_json::from_slice::<Value>(&line) else { continue };
            if !msg.is_object() {
                continue;
            }
            if let Some(reply) = self.answer(&msg) {
                if self.send(&reply).is_err() {
                    break;
                }
            }
        }
    }

    /// The session this server belongs to and its board, if it was started with this server as its
    /// channel; else why it stays idle. (Its registry entry can land just after Claude Code starts its
    /// servers.) None when it's stopped first.
    fn find(&self, argv: Option<Vec<String>>) -> Option<Result<Found, String>> {
        let mut found = None;
        for _ in 0..10 {
            let pid = claude_pid(std::process::id() as i64, &self.registry, ps_parent);
            if let Some((pid, s)) = pid.and_then(|p| Some((p, session(p, &self.registry)?))) {
                found = Some((pid, s));
                break;
            }
            if self.stop.wait(Duration::from_secs(1)) {
                return None;
            }
        }
        let Some((pid, s)) = found else {
            return Some(Err("not started by a Claude Code session: idle".into()));
        };
        let argv = argv.unwrap_or_else(|| ps("args", pid).split_whitespace().map(str::to_string).collect());
        if !loaded_as_channel(&argv, &self.name) {
            return Some(Err(format!(
                "this session wasn't started with {DEV_FLAG} server:{}, so Claude Code would drop its events: idle",
                self.name
            )));
        }
        match board_server(s.cwd.as_deref(), &self.claude_json, &self.env, self.here.as_deref()) {
            Some(board) => Some(Ok((pid, board))),
            None => Some(Err(format!(
                "no message-board MCP server (with a URL and token) set up for {}: idle",
                s.cwd.as_deref().unwrap_or("None")
            ))),
        }
    }

    /// Find the session and, if it was started with this server as its channel, relay its messages.
    pub fn start(&self, argv: Option<Vec<String>>) {
        match self.find(argv) {
            Some(Ok((pid, board))) => {
                *self.board.lock().unwrap() = Some(board);
                self.relay(pid);
            }
            Some(Err(why)) => log(&why),
            None => {}
        }
    }

    /// Long-poll the board for the session's messages and push each one in.
    fn relay(&self, pid: i64) {
        let Some((url, token)) = self.board.lock().unwrap().clone() else { return };
        let core = match Core::with_timeout(&url, &token, Duration::from_secs(WAIT + 20)) {
            Ok(core) => core,
            Err(e) => return log(&format!("{e:#}")),
        };
        while !self.ready.wait(Duration::from_secs(1)) {
            if self.stop.is_set() {
                return;
            }
        }
        let (mut after, mut delay, mut announced): (Option<String>, u64, Option<String>) = (None, 2, None);
        let mut transcript: Option<Transcript> = None;
        let mut out = Outbox::default();
        let mut told_node: Option<(String, u64)> = None;
        while !self.stop.is_set() {
            let Some(s) = session(pid, &self.registry) else {
                self.stop.wait(Duration::from_secs(5));
                continue;
            };
            // the session's attached from this poll on (core marks it as it takes the poll), so a stop while
            // the first poll is out still detaches it
            let attached = self.attached.lock().unwrap().replace(s.session_id.clone());
            if let Some(old) = attached.as_ref().filter(|a| **a != s.session_id) {
                detach(&url, &token, old); // (core gives back what that one had out and hadn't read)
                out = Outbox::default();
            }
            if transcript.as_ref().is_none_or(|t| t.session != s.session_id) {
                transcript = Some(Transcript::new(&s.session_id, &self.projects));
            }
            if let Some(t) = transcript.as_mut() {
                out.update(&t.look(&self.projects, &self.name), s.idle_since, Instant::now());
            }
            let wait = if out.busy() { WAIT_OUT } else { WAIT }.to_string();
            let told = out.told();
            let mut q = vec![
                ("session_id", s.session_id.as_str()),
                ("name", s.name.as_deref().unwrap_or("")),
                ("cwd", s.cwd.as_deref().unwrap_or("")),
                ("wait", wait.as_str()),
                ("proto", PROTOCOL),
            ];
            if let Some(a) = &after {
                q.push(("after", a.as_str()));
            }
            for (k, ids) in &told {
                if !ids.is_empty() {
                    q.push((k, ids.as_str()));
                }
            }
            let path = format!("/v1/node/channel/next{}", api::query(&q));
            let d = match core.request("GET", &path, None, &[]) {
                Err(e) => {
                    log(&format!("{e:#}"));
                    self.stop.wait(Duration::from_secs(delay));
                    delay = (delay * 2).min(60);
                    continue;
                }
                Ok((status, err)) if status != 200 => {
                    let said = err["message"].as_str().map_or_else(|| err.to_string(), str::to_string);
                    log(&format!("{url}: {status} {}", first_n(&said, 200)));
                    // 404: a board from before channels
                    self.stop.wait(Duration::from_secs(if status == 404 { 300 } else { 60 }));
                    continue;
                }
                Ok((_, d)) => d,
            };
            out.sent();
            delay = 2;
            if announced.as_deref() != Some(s.session_id.as_str()) {
                log(&format!("delivering @{}'s board messages into session {}", text(&d["handle"]), s.session_id));
                announced = Some(s.session_id.clone());
            }
            for item in d["items"].as_array().into_iter().flatten() {
                if self.push(item).is_err() {
                    return;
                }
                if let Some(id) = item["id"].as_i64() {
                    out.written.insert(id, Instant::now());
                }
                let to = (text(&d["handle"]), item["channel_id"].as_u64().unwrap_or(0));
                if !to.0.is_empty() && to.1 != 0 && told_node.as_ref() != Some(&to) {
                    self.tell_node(&to.0, to.1);
                    told_node = Some(to);
                }
            }
            after = match &d["cursor"] {
                Value::Null => None,
                c => Some(text(c)),
            };
        }
    }

    /// Tells the node a post from `channel` went into the agent's session (`session.channel`), within a second;
    /// a node that isn't there, or doesn't know the op yet, only costs a line in the log.
    fn tell_node(&self, handle: &str, channel: u64) {
        let Some(socket) = &self.node else { return };
        let req = SocketSessionChannelRequest {
            agent: MemberRef { name: handle.into(), ..Default::default() }.into(),
            channel: ChannelRef { id: format!("ch_{channel}"), ..Default::default() }.into(),
            ..Default::default()
        };
        let line = socketwire::request(Some("session.channel"), Some(&json!(1)), &req).to_json();
        match crate::hooks::send(socket, &line, Instant::now() + Duration::from_secs(1)) {
            Ok(answer) if answer.contains("\"error\"") => log(&format!("the node on session.channel: {answer}")),
            Ok(_) => {}
            Err(e) => log(&format!("the node on session.channel: {e}")),
        }
    }

    /// Stop relaying and detach from the board, once (stdin closed, or a stop signal).
    fn finish(&self) {
        self.stop.set();
        let attached = self.attached.lock().unwrap().take();
        let board = self.board.lock().unwrap().clone();
        if let (Some(session_id), Some((url, token))) = (attached, board) {
            detach(&url, &token, &session_id);
        }
    }
}

fn detach(url: &str, token: &str, session_id: &str) {
    // a failure is fine: it lapses by itself within a couple of minutes
    if let Ok(core) = Core::with_timeout(url, token, Duration::from_secs(5)) {
        let _ = core.call("DELETE", &format!("/v1/node/channel/{}", api::part(session_id)), None);
    }
}

/// The signals that end it as closing stdin does: SIGTERM, and SIGINT and SIGHUP, which a session's
/// end sends too (Ctrl-C, a closed terminal). Each used to kill it on the spot without detaching, so the
/// session's lease ran on for up to 80 s with nobody taking its posts (#board-eng [7940]).
#[cfg(unix)]
pub const STOP_SIGNALS: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// A stop signal ends it as closing stdin does (detached, exit 0): the signals are blocked here, before any
/// other thread starts, and one thread waits for them.
#[cfg(unix)]
fn on_stop_signals(channel: Arc<Channel>) {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for sig in STOP_SIGNALS {
            libc::sigaddset(&mut set, sig);
        }
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return;
        }
        std::thread::spawn(move || {
            let mut sig = 0;
            if libc::sigwait(&set, &mut sig) == 0 {
                channel.finish();
                std::process::exit(0);
            }
        });
    }
}

/// Windows: no signals; it ends as stdin closes (a console's Ctrl-C ends it as before).
#[cfg(windows)]
fn on_stop_signals(_channel: Arc<Channel>) {}

/// `pointman channel`: what Claude Code starts. Stdout is the protocol, so logs go to stderr.
pub fn run(name: &str, node: Option<PathBuf>) -> Result<()> {
    let mut channel = Channel::new(name, Box::new(std::io::stdout()));
    channel.node = node;
    let channel = Arc::new(channel);
    on_stop_signals(channel.clone());
    let relay = channel.clone();
    std::thread::spawn(move || relay.start(None));
    channel.serve(std::io::stdin().lock());
    channel.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Read;
    use std::net::TcpListener;
    use std::time::Instant;

    /// What a test's channel wrote to stdout.
    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Out {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    /// A channel that touches nothing real: its registry and ~/.claude.json are in `dir`, and it sees
    /// no environment.
    fn channel(dir: &Path) -> (Channel, Out) {
        let out = Out::default();
        let mut c = Channel::new(NAME, Box::new(out.clone()));
        c.registry = dir.join("sessions");
        c.claude_json = dir.join("claude.json");
        c.projects = dir.join("projects");
        c.env = |_| None;
        (c, out)
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-channel-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        d
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn pair(a: &str, b: &str) -> Option<(String, String)> {
        Some((a.to_string(), b.to_string()))
    }

    #[test]
    fn the_handshake_declares_a_channel_on_a_revision_that_can_carry_one() {
        let (c, _) = channel(Path::new("/nonexistent"));
        let r = c
            .answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                            "params": {"protocolVersion": "2025-06-18"}}))
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["capabilities"], json!({"experimental": {"claude/channel": {}}}));
        assert!(r["result"]["instructions"].as_str().unwrap().contains("source=\"message-board-channel\""));
        assert_eq!(r["result"]["serverInfo"]["name"], NAME);
        let newer = c
            .answer(&json!({"jsonrpc": "2.0", "id": 2, "method": "initialize",
                            "params": {"protocolVersion": "2026-07-28"}}))
            .unwrap();
        assert_eq!(newer["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(c.answer(&json!({"jsonrpc": "2.0", "id": 3, "method": "ping"})).unwrap()["result"], json!({}));
        let unknown = c.answer(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"})).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        assert_eq!(unknown["error"]["message"], "message-board-channel has no tools/list");
        assert!(!c.ready.is_set());
        assert_eq!(c.answer(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})), None);
        assert!(c.ready.is_set());
        // a response from Claude Code (no method) gets nothing back; id 0 is an id
        assert_eq!(c.answer(&json!({"jsonrpc": "2.0", "id": 5, "result": {}})), None);
        assert!(c.answer(&json!({"jsonrpc": "2.0", "id": 0, "method": "ping"})).is_some());
    }

    #[test]
    fn serve_answers_each_line_and_skips_what_isnt_a_request() {
        let (c, out) = channel(Path::new("/nonexistent"));
        let stdin = "not json\n[1, 2]\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\r\n\
                     {\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        c.serve(stdin.as_bytes());
        let lines: Vec<Value> = out.text().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines, vec![json!({"jsonrpc": "2.0", "id": 7, "result": {}})]);
        assert!(c.ready.is_set());
    }

    #[cfg(unix)]
    #[test]
    fn it_only_relays_when_the_session_has_it_as_a_channel() {
        let ch = "server:message-board-channel";
        assert!(loaded_as_channel(&args(&["claude", DEV_FLAG, ch]), NAME));
        let resumed = ["claude", "--resume", "S1", DEV_FLAG, "server:other", ch, "--model", "opus"];
        assert!(loaded_as_channel(&args(&resumed), NAME));
        assert!(loaded_as_channel(&args(&["claude", &format!("{DEV_FLAG}={ch}")]), NAME));
        assert!(loaded_as_channel(&args(&["claude", &format!("{DEV_FLAG}=server:x,{ch}")]), NAME));
        assert!(!loaded_as_channel(&args(&["claude"]), NAME));
        assert!(!loaded_as_channel(&args(&["claude", "--channels", ch]), NAME));
        assert!(!loaded_as_channel(&args(&["claude", DEV_FLAG, "server:message-board"]), NAME));
        assert!(!loaded_as_channel(&args(&["claude", DEV_FLAG, "server:a", "--model", ch]), NAME));
        // started without the flag: it finds its session but never looks for the board
        let dir = tmp("noflag");
        let ppid = unsafe { libc::getppid() };
        let entry = json!({"sessionId": "S1", "cwd": dir.to_str()});
        std::fs::write(dir.join(format!("sessions/{ppid}.json")), entry.to_string()).unwrap();
        let user = json!({"url": "https://b.test/mcp", "headers": {"Authorization": "Bearer t"}});
        std::fs::write(dir.join("claude.json"), json!({"mcpServers": {"pointman": user}}).to_string()).unwrap();
        let (c, _) = channel(&dir);
        let why = c.find(Some(args(&["claude"]))).unwrap().unwrap_err();
        assert!(why.contains(&format!("wasn't started with {DEV_FLAG} {ch}, so")), "{why}");
        c.start(Some(args(&["claude"])));
        assert!(c.board.lock().unwrap().is_none() && c.attached.lock().unwrap().is_none());
        // with the flag, that session and its board
        let (pid, board) = c.find(Some(args(&["claude", DEV_FLAG, ch]))).unwrap().unwrap();
        assert_eq!((pid, board), (ppid as i64, pair("https://b.test", "t").unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_finds_its_session_and_board() {
        let dir = tmp("finds");
        let reg = dir.join("sessions");
        let entry = json!({"sessionId": "S9", "name": "scene-3", "cwd": "/p/scene"});
        std::fs::write(reg.join("300.json"), entry.to_string()).unwrap();
        std::fs::write(reg.join("400.json"), "{not json").unwrap();
        std::fs::write(reg.join("500.json"), json!({"cwd": "/p"}).to_string()).unwrap();
        // pointman channel <- a shell <- claude
        let parents: HashMap<i64, i64> = [(100, 200), (200, 300), (300, 1)].into();
        assert_eq!(claude_pid(100, &reg, |p| parents.get(&p).copied().unwrap_or(0)), Some(300));
        assert_eq!(claude_pid(200, &reg, |p| if p == 200 { 1 } else { 0 }), None);
        assert_eq!(claude_pid(100, &reg, |p| p + 1), None); // six steps up, none in the registry
        let s9 = Session {
            session_id: "S9".into(),
            name: Some("scene-3".into()),
            cwd: Some("/p/scene".into()),
            idle_since: None,
        };
        assert_eq!(session(300, &reg), Some(s9));
        // idle, since Claude Code says when (milliseconds); busy, not
        let at = |status: &str| json!({"sessionId": "S7", "status": status, "statusUpdatedAt": 1792302471147u64});
        std::fs::write(reg.join("700.json"), at("idle").to_string()).unwrap();
        assert_eq!(session(700, &reg).unwrap().idle_since, Some(1792302471.147));
        std::fs::write(reg.join("700.json"), at("busy").to_string()).unwrap();
        assert_eq!(session(700, &reg).unwrap().idle_since, None);
        assert_eq!(session(400, &reg), None);
        assert_eq!(session(500, &reg), None);
        assert_eq!(session(600, &reg), None);
        let cj = dir.join("claude.json");
        let user = json!({"type": "http", "url": "https://board.example/mcp",
                          "headers": {"Authorization": "Bearer user-t"}});
        let scene = json!({"type": "http", "url": "https://board.example/mcp/",
                           "headers": {"Authorization": "Bearer scene-t"}});
        let config = json!({"mcpServers": {"message-board": user},
                            "projects": {"/p/scene": {"mcpServers": {"message-board": scene}}}});
        std::fs::write(&cj, config.to_string()).unwrap();
        assert_eq!(board_server(Some("/p/scene"), &cj, &no_env, None), pair("https://board.example", "scene-t"));
        assert_eq!(board_server(Some("/elsewhere"), &cj, &no_env, None), pair("https://board.example", "user-t"));
        assert_eq!(board_server(None, &cj, &no_env, None), pair("https://board.example", "user-t"));
        assert_eq!(board_server(Some("/p"), &dir.join("missing.json"), &no_env, None), None);
        let env = |n: &str| match n {
            "BOARD_URL" => Some("http://127.0.0.1:8787/mcp".to_string()),
            "BOARD_TOKEN" => Some("env-t".to_string()),
            _ => None,
        };
        assert_eq!(board_server(Some("/p/scene"), &cj, &env, None), pair("http://127.0.0.1:8787", "env-t"));
        // both or neither: an address alone doesn't override the config
        let half = |n: &str| (n == "BOARD_URL").then(|| "http://127.0.0.1:8787".to_string());
        assert_eq!(board_server(Some("/p/scene"), &cj, &half, None), pair("https://board.example", "scene-t"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_board_is_found_in_either_form_of_its_mcp_entry() {
        // `pointman mcp` through the node, as the node writes it: its token, for this machine's core
        let node = json!({"type": "stdio", "command": "/x/pointman", "args": ["mcp"], "env": {"MB_TOKEN": "tok-node"}});
        let remote = json!({"type": "http", "url": "https://b.test/mcp",
                            "headers": {"Authorization": "Bearer tok-remote"}});
        assert_eq!(board_of(&node), pair("", "tok-node"));
        assert_eq!(board_of(&json!({"env": {"MB_TOKEN": "Bearer tok-b"}})), pair("", "tok-b"));
        assert_eq!(board_of(&remote), pair("https://b.test", "tok-remote"));
        assert_eq!(board_of(&json!({"type": "stdio", "command": "x"})), None);
        // the Python `pointman mcp`'s form is gone (MB-379): no machine has it
        assert_eq!(board_of(&json!({"env": {"MB_BOARD_URL": "https://b.test", "MB_BOARD_TOKEN": "t"}})), None);
        let dir = tmp("forms");
        let cj = dir.join(".claude.json");
        let config = json!({"mcpServers": {"pointman": node},
                            "projects": {"/p": {"mcpServers": {"message-board": remote}}}});
        std::fs::write(&cj, config.to_string()).unwrap();
        let here = Some("https://core.test/");
        assert_eq!(board_server(Some("/elsewhere"), &cj, &no_env, here), pair("https://core.test", "tok-node"));
        assert_eq!(board_server(Some("/p"), &cj, &no_env, here), pair("https://b.test", "tok-remote"));
        assert_eq!(board_server(None, &cj, &no_env, None), None, "no agent.toml: no address");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn item() -> Value {
        json!({"id": 4759, "channel_id": 4740, "name": "Rust pointman:  the CLI half", "dm": false,
               "in_thread": null, "author": "rsboard", "why": "mention",
               "body": "@rschan  port\n\nthe channel", "context": [
                   {"id": 4740, "author": "pm-cli", "body": "the plan"},
                   {"id": 4759, "author": "rsboard", "body": "@rschan port the channel"}]})
    }

    #[test]
    fn a_message_as_the_session_sees_it() {
        let i = item();
        assert_eq!(
            item_lines(&i, i["context"].as_array().unwrap()),
            vec![
                "[4759] mention from @rsboard in “Rust pointman: the CLI half” (channel 4740):",
                "    @rschan port the channel",
                "    channel so far:",
                "      @pm-cli: the plan",
                "    → reply with create_post(in_thread=\"post_4759\", blocks=[\"…\"]): it goes in this post's thread \
                 (channel=\"ch_4740\" instead: in the channel, for news all of it needs)",
            ]
        );
        // a DM, cut short, with only its last six earlier posts
        let long = "é".repeat(PROMPT_BODY + 10);
        let dm = json!({"id": 9, "channel_id": 30210, "name": "", "dm": true, "author": "james", "why": "dm",
                        "body": long});
        let earlier: Vec<Value> = (1..=8).map(|n| json!({"id": n, "author": "a", "body": "x".repeat(300)})).collect();
        let lines = item_lines(&dm, &earlier);
        assert_eq!(lines[0], "[9] DM from @james (channel 30210):");
        assert_eq!(lines[1], format!("    {} … (cut short: get_post(9) has all of it)", "é".repeat(PROMPT_BODY)));
        assert_eq!(lines.len(), 2 + 1 + 6 + 1);
        assert_eq!(lines[3], format!("      @a: {}", "x".repeat(240)));
        assert_eq!(
            lines.last().unwrap(),
            "    → reply with create_post(channel=\"ch_30210\", blocks=[\"…\"]) (in_thread=<a post> answers in that \
             post's thread)"
        );
        // core sent only part of a long body: a reply to the agent's post, in that post's thread
        let part = json!({"id": 3, "channel_id": 2, "name": "c", "in_thread": 2, "author": "a", "why": "reply",
                          "body": "hi", "length": 5000});
        let lines = item_lines(&part, &[]);
        assert_eq!(lines[0], "[3] reply from @a in “c” (channel 2) › thread of [2]:");
        assert_eq!(lines[1], "    hi … (cut short: get_post(3) has all of it)");
        assert_eq!(
            lines.last().unwrap(),
            "    → reply with create_post(in_thread=\"post_3\", blocks=[\"…\"]): it goes in [2]'s thread"
        );
    }

    #[test]
    fn a_reminder_is_answered_where_the_promise_is_not_the_dm() {
        // @board's wake-timer reminder (MB-795) comes as a DM: the update goes where the promise is (MB-796), the
        // channel itself for one made there, its thread for one made in a thread
        let dm = |reminder: Value| {
            json!({"id": 40, "channel_id": 30210, "dm": true, "author": "board", "why": "dm", "body": "⏰",
                   "reminder": reminder})
        };
        assert_eq!(
            item_lines(&dm(json!({"channel": 7, "post": 12, "in_thread": null})), &[]).last().unwrap(),
            "    → post your update in channel 7, not this DM: create_post(channel=\"ch_7\", reply_to=\"post_12\", \
             blocks=[\"…\"]), where your promise [12] is (a new `expect` if it needs longer)"
        );
        assert_eq!(
            item_lines(&dm(json!({"channel": 7, "post": 12, "in_thread": 9})), &[]).last().unwrap(),
            "    → post your update in channel 7, not this DM: create_post(in_thread=\"post_12\", blocks=[\"…\"]), \
             where your promise [12] is (a new `expect` if it needs longer)"
        );
    }

    #[test]
    fn where_the_answer_goes_as_the_wake_prompt_says() {
        // wake_prompts.py's answer_line (James, thread 649 [16405]): a reply in a thread it follows, in that thread
        let reply = json!({"id": 30, "channel_id": 20, "name": "Loft", "in_thread": 25, "author": "james",
                           "why": "thread", "body": "warmer?"});
        let lines = item_lines(&reply, &[json!({"id": 25, "author": "scene", "body": "too blue?"})]);
        assert_eq!(lines[0], "[30] thread from @james in “Loft” (channel 20) › thread of [25]:");
        assert_eq!(lines[2], "    thread so far:");
        assert_eq!(
            lines.last().unwrap(),
            "    → reply with create_post(in_thread=\"post_30\", blocks=[\"…\"]): it goes in [25]'s thread"
        );
        // a person's post in a channel it's in: in that post's thread, or the channel for news all of it needs
        let channel = json!({"id": 31, "channel_id": 20, "name": "Loft", "author": "james", "why": "channel",
                             "body": "x"});
        assert_eq!(item_lines(&channel, &[])[0], "[31] channel from @james in “Loft” (channel 20):");
        // a post in a DM and a job's result: in the channel
        let plain = "    → reply with create_post(channel=\"ch_20\", blocks=[\"…\"]) (in_thread=<a post> answers in \
                     that post's thread)";
        for i in [
            json!({"id": 30, "channel_id": 20, "dm": true, "author": "james", "why": "dm", "body": "x"}),
            json!({"id": 30, "channel_id": 20, "name": "c", "author": "editor", "why": "job", "body": "x",
                   "job": {"id": 5, "kind": "blender.render"}}),
        ] {
            assert_eq!(item_lines(&i, &[]).last().unwrap(), plain, "{i}");
        }
        // no reason given: a post
        let bare = json!({"id": 32, "channel_id": 20, "name": "c", "author": "james", "body": "x"});
        assert_eq!(item_lines(&bare, &[])[0], "[32] post from @james in “c” (channel 20):");
    }

    #[test]
    fn a_delivery_says_its_files_and_a_jobs_result_says_its_job() {
        // @linux's 13333: three as_is files, posted by the machine, naming the agent (PFE-29)
        let files = json!([{"id": 1903, "version": 2, "title": "C0028-f100.mov"},
                           {"id": 1904, "version": null, "title": "C0028-f180.mov"}]);
        let delivery = json!({"id": 13333, "channel_id": 10399, "name": "Spacesheep v1", "author": "linux",
                              "why": "mention", "body": "@editor C0028 again", "files": files});
        let lines = item_lines(&delivery, &[]);
        assert_eq!(lines[0], "[13333] mention from @linux in “Spacesheep v1” (channel 10399):");
        assert_eq!(
            lines[2],
            "    files: pointman://asset/1903 (C0028-f100.mov, v2), pointman://asset/1904 (C0028-f180.mov)"
        );
        // no files: no line, as before
        assert!(!item_lines(&item(), &[]).iter().any(|l| l.contains("files:")));
        // its own post, a job's result (core's `job` inbox reason), in the thread it asked in
        let result = json!({"id": 13900, "channel_id": 13800, "name": "Loft", "in_thread": 13850, "author": "editor",
                            "why": "job", "body": "Rendered 10 frames", "job": {"id": 512, "kind": "blender.render"},
                            "files": [{"id": 1950, "version": 1, "title": "loft.mp4"}]});
        let lines = item_lines(&result, &[]);
        assert_eq!(
            lines[0],
            "[13900] job 512 (blender.render) done: its result, posted as you in “Loft” (channel 13800) › thread of \
             [13850]:"
        );
        assert_eq!(lines[2], "    files: pointman://asset/1950 (loft.mp4, v1)");
    }

    #[test]
    fn an_event_carries_who_and_where() {
        let e = event(&item());
        assert_eq!(e["meta"], json!({"from": "rsboard", "channel_id": "4740", "message_id": "4759"}));
        assert!(e["content"].as_str().unwrap().contains("@pm-cli: the plan"));
        let top = event(&json!({"id": 12, "channel_id": 12, "name": "g", "author": "james", "why": "mention",
                                "body": "relight the loft"}));
        assert_eq!(top["meta"], json!({"from": "james", "channel_id": "12", "message_id": "12"}));
        assert!(top["content"].as_str().unwrap().contains("create_post(in_thread=\"post_12\""));
    }

    /// A stand-in for core on 127.0.0.1: answers the channel's long poll (one message, then nothing
    /// new) and its detach, and keeps each request line.
    fn fake_core() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let lines = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let mut req = Vec::new();
                let mut b = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match conn.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&b[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                let polls = {
                    let mut seen = lines.lock().unwrap();
                    seen.push(line.clone());
                    seen.iter().filter(|l| l.starts_with("GET")).count()
                };
                let body = if line.starts_with("DELETE") {
                    json!({"ok": true})
                } else if polls == 1 {
                    json!({"handle": "message-board-56", "cursor": 77, "items": [
                        {"id": 77, "channel_id": 77, "name": "Loft", "author": "james", "why": "mention",
                         "body": "@message-board-56 relight the loft", "context": []}]})
                } else {
                    std::thread::sleep(Duration::from_millis(50));
                    json!({"handle": "message-board-56", "cursor": 77, "items": []})
                };
                let body = body.to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = conn.write_all(format!("{head}{body}").as_bytes());
            }
        });
        (url, seen)
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Transcript lines as Claude Code writes them, for channel `name` and post `id`.
    fn queued(name: &str, id: i64) -> String {
        let tag =
            format!(r#"<channel source=\"{name}\" from=\"james\" channel_id=\"5\" message_id=\"{id}\">\n[{id}] hi"#);
        format!(
            r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"t","sessionId":"S1","content":"{tag}"}}"#
        )
    }

    #[test]
    fn what_claude_code_took_is_read_from_its_transcript() {
        let tag = r#"<channel source=\"pointman-agent-channel\" from=\"james\" channel_id=\"7940\" message_id=\"13060\">\n[13060] mention"#;
        let line = |l: String| taken(l.as_bytes(), "pointman-agent-channel");
        assert_eq!(line(queued("pointman-agent-channel", 13060)), Some((Taken::Queued, 13060)));
        // put into the conversation: a user turn (text, or parts), or a queued command taken mid-turn
        assert_eq!(
            line(format!(r#"{{"type":"user","message":{{"role":"user","content":"{tag}"}}}}"#)),
            Some((Taken::Read, 13060))
        );
        assert_eq!(
            line(format!(r#"{{"type":"user","message":{{"content":[{{"type":"text","text":"{tag}"}}]}}}}"#)),
            Some((Taken::Read, 13060))
        );
        assert_eq!(
            line(format!(r#"{{"type":"attachment","attachment":{{"type":"queued_command","prompt":"{tag}"}}}}"#)),
            Some((Taken::Read, 13060))
        );
        // another channel's, a removal from the queue, and text that only quotes the tag aren't ours
        assert_eq!(line(queued("message-board-channel", 13060)), None);
        assert_eq!(line(format!(r#"{{"type":"queue-operation","operation":"remove","content":"{tag}"}}"#)), None);
        assert_eq!(
            line(format!(r#"{{"type":"user","message":{{"content":"see {tag}"}}}}"#)),
            None,
            "quoted, not its own"
        );
        assert_eq!(line(r#"{"type":"assistant","message":{"content":"ok"}}"#.into()), None);
        assert_eq!(line("not json message_id=".into()), None);
    }

    #[test]
    fn the_transcript_is_read_from_where_it_was_on_attaching() {
        let dir = tmp("transcript");
        let projects = dir.join("projects");
        std::fs::create_dir_all(projects.join("-p-mb")).unwrap();
        let file = projects.join("-p-mb/S1.jsonl");
        std::fs::write(&file, format!("{}\n", queued(NAME, 1))).unwrap();
        // what was there before isn't news
        let mut t = Transcript::new("S1", &projects);
        assert_eq!(t.look(&projects, NAME), vec![]);
        // a whole line appended is; half a line waits for the rest
        let two = queued(NAME, 2);
        let (head, tail) = two.split_at(20);
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        write!(f, "{}\n{head}", queued(NAME, 3)).unwrap();
        assert_eq!(t.look(&projects, NAME), vec![(Taken::Queued, 3)]);
        writeln!(f, "{tail}").unwrap();
        assert_eq!(t.look(&projects, NAME), vec![(Taken::Queued, 2)]);
        // a new session's file comes later: all of it is news
        let mut fresh = Transcript::new("S2", &projects);
        assert_eq!(fresh.look(&projects, NAME), vec![]);
        std::fs::write(projects.join("-p-mb/S2.jsonl"), format!("{}\n", queued(NAME, 4))).unwrap();
        assert_eq!(fresh.look(&projects, NAME), vec![(Taken::Queued, 4)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn posts_out_are_got_read_or_given_back() {
        let t0 = Instant::now();
        let mut o = Outbox::default();
        for id in [1, 2, 3, 4] {
            o.written.insert(id, t0);
        }
        o.update(&[(Taken::Queued, 1), (Taken::Queued, 2), (Taken::Read, 2), (Taken::Queued, 9)], None, t0);
        assert_eq!(o.told()[0].1, "1,2");
        assert_eq!(o.told()[1].1, "2");
        assert!(o.busy());
        o.sent();
        // never queued in NOT_TAKEN: Claude Code dropped them (channels off), so they go back
        o.update(&[], None, t0 + NOT_TAKEN);
        assert_eq!(o.told()[2].1, "3,4");
        o.sent();
        // queued and still unread, the session busy: in hand however long its turn takes
        o.update(&[], None, t0 + Duration::from_secs(600));
        assert_eq!(o.told()[2].1, "");
        // idle long enough to have drained its queue: let go
        let idle = Some(epoch() - DRAINED_SECS - 1.0);
        o.update(&[], idle, t0 + Duration::from_secs(600));
        assert_eq!(o.told()[2].1, "1");
        assert!(!o.busy());
    }

    /// A stand-in for the node's socket: answers each line as the node does and keeps it.
    #[cfg(unix)]
    fn fake_node(dir: &Path) -> (PathBuf, Arc<Mutex<Vec<String>>>) {
        let path = dir.join("node.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let lines = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let mut line = String::new();
                if std::io::BufReader::new(&conn).read_line(&mut line).is_ok() {
                    lines.lock().unwrap().push(line.trim().to_string());
                    let _ = conn.write_all(b"{\"id\": 1, \"ok\": true, \"moved\": true}\n");
                }
            }
        });
        (path, seen)
    }

    /// Each post's channel goes to the node as the post goes in (EXT-131): a resident session gets its posts this way,
    /// never as `agent.prompt`, so this is what moves the agent's latest channel. Once per channel, not per poll.
    #[cfg(unix)]
    #[test]
    fn the_node_hears_each_posts_channel() {
        let dir = tmp("node");
        let entry = json!({"pid": 4243, "sessionId": "S1", "name": "message-board-56", "cwd": "/p/mb"});
        std::fs::write(dir.join("sessions/4243.json"), entry.to_string()).unwrap();
        let (url, seen) = fake_core();
        let (node, told) = fake_node(&dir);
        let (mut c, out) = channel(&dir);
        c.node = Some(node);
        let c = Arc::new(c);
        *c.board.lock().unwrap() = Some((url, "x".into()));
        let relay = c.clone();
        let th = std::thread::spawn(move || relay.relay(4243));
        c.ready.set();
        until("the node told", || !told.lock().unwrap().is_empty());
        assert!(out.text().contains("notifications/claude/channel"));
        let line: Value = serde_json::from_str(&told.lock().unwrap()[0]).unwrap();
        assert_eq!(
            (line["op"].as_str(), line["agent"]["name"].as_str(), line["channel"]["id"].as_str()),
            (Some("session.channel"), Some("message-board-56"), Some("ch_77"))
        );
        until("more polls", || seen.lock().unwrap().iter().filter(|l| l.starts_with("GET")).count() >= 3);
        c.finish();
        th.join().unwrap();
        let told = told.lock().unwrap().clone();
        assert_eq!(told.len(), 1, "{told:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_relay_pushes_each_message_into_the_session() {
        let dir = tmp("relay");
        let entry = |sid: &str| json!({"pid": 4242, "sessionId": sid, "name": "message-board-56", "cwd": "/p/mb"});
        std::fs::write(dir.join("sessions/4242.json"), entry("S1").to_string()).unwrap();
        let (url, seen) = fake_core();
        let (c, out) = channel(&dir);
        let c = Arc::new(c);
        *c.board.lock().unwrap() = Some((url, "x".into()));
        let relay = c.clone();
        let th = std::thread::spawn(move || relay.relay(4242));
        // nothing goes out before the handshake is done
        std::thread::sleep(Duration::from_millis(200));
        assert!(seen.lock().unwrap().is_empty());
        c.ready.set();
        until("the message", || out.text().contains("notifications/claude/channel"));
        assert_eq!(c.attached.lock().unwrap().as_deref(), Some("S1"));
        let note: Value = serde_json::from_str(out.text().lines().next().unwrap()).unwrap();
        assert_eq!(note["method"], "notifications/claude/channel");
        assert_eq!(note["params"]["meta"], json!({"from": "james", "channel_id": "77", "message_id": "77"}));
        let content = note["params"]["content"].as_str().unwrap();
        assert!(content.contains("relight the loft") && content.contains("create_post(in_thread=\"post_77\""), "{content}");
        until("the next poll", || seen.lock().unwrap().len() >= 2);
        {
            let seen = seen.lock().unwrap();
            let first = "GET /v1/node/channel/next?session_id=S1&name=message-board-56&cwd=%2Fp%2Fmb&wait=50&proto=2 ";
            assert!(seen[0].starts_with(first), "{}", seen[0]);
            // a post out and not yet read: the next polls come soon, so what Claude Code does reaches core
            assert!(seen[1].contains("&wait=5&proto=2&after=77 "), "{}", seen[1]);
        }
        // Claude Code queues it, then puts it into the conversation: core hears both
        std::fs::create_dir_all(dir.join("projects/-p-mb")).unwrap();
        let tag = r#"<channel source=\"message-board-channel\" from=\"james\" channel_id=\"77\" message_id=\"77\">\n[77] mention"#;
        std::fs::write(
            dir.join("projects/-p-mb/S1.jsonl"),
            format!(
                "{}\n{}\n",
                format_args!(r#"{{"type":"queue-operation","operation":"enqueue","content":"{tag}"}}"#),
                format_args!(r#"{{"type":"user","message":{{"role":"user","content":"{tag}"}}}}"#)
            ),
        )
        .unwrap();
        until("got and read", || seen.lock().unwrap().iter().any(|l| l.contains("&got=77&read=77 ")));
        until("a long poll again", || seen.lock().unwrap().last().is_some_and(|l| l.contains("&wait=50&")));
        // after /clear the session has a new id: the old one is detached and the new one polled
        std::fs::write(dir.join("sessions/4242.json"), entry("S2").to_string()).unwrap();
        until("the new session", || c.attached.lock().unwrap().as_deref() == Some("S2"));
        // the relay attaches S2 before it detaches S1 and polls for S2, so both are waited for (MB-582: under a
        // full parallel run they came after the check)
        until("S1 detached", || seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/node/channel/S1 ")));
        until("S2 polled", || {
            seen.lock().unwrap().iter().any(|l| l.contains("session_id=S2&") && l.contains("after=77"))
        });
        // closing detaches the session it's on
        c.finish();
        th.join().unwrap();
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/node/channel/S2 ")));
        assert_eq!(out.text().matches("notifications/claude/channel").count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
