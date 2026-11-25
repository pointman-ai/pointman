//! What a client may send (VEL-44: Pointman Next on James's own board). A client writes whatever it's asked unless
//! it's given [`Writes::None`] (only the named reads in [`READS`] go out) or [`Writes::Thread`] (those reads, and the
//! few writes that land in that one thread). A call that isn't let through never leaves the machine: it comes back as
//! [`Error::Withheld`].
//!
//! Reads are let through by name, never by HTTP method: some reads go out as POST, and some calls that look like reads
//! change something (TakeInbox takes your inbox's items, UpdateThreadReadState marks a thread read). A method that
//! isn't in [`READS`] is a write, whatever its verb.
//!
//! Two places can say it, and the stricter wins: the client's own ([`crate::Client::with_writes`]), and the process's
//! ([`lock_process`]), which an app sets once at launch and nothing can loosen after, so a client made anywhere in it
//! (a crate that makes its own) is held too.

use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::Error;

/// What a [`crate::Client`] may write.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Writes {
    /// anything (the node CLI's, and every client unless it's told otherwise)
    #[default]
    All,
    /// nothing: only the named reads go out, and a pairing code's trade for a token (CreateApp with no token)
    None,
    /// the named reads, and writes in this channel only (its id, `ch_N`), its threads included
    Thread(String),
}

/// The methods that only read: each one's handler in core read through (VEL-44's audit), none changing what anyone
/// sees as it answers. Two do write something of core's own: GetTrace keeps the runs it works out in a cache table
/// (`run_turns`, as it does for every app that opens Traces), and ListNeedsYou notes an audit row, but only for a
/// node's token sending `Pointman-Reads-As: owner`, which this client never sends. GetToday builds its sections from
/// reads alone (VEL-44's audit of core's server/v1/today.py: SELECTs, and the nodes' extensions as they reported them;
/// the inbox it counts isn't taken). SearchPosts notes which tasks it showed a person (`search_impressions`, for
/// search's ranking): allowed, as it changes nothing anyone sees (VEL-67). ListAsked is the other half of ListNeedsYou's
/// own query (server/v1/conversations.py's `waiting_items`), and ListNeedRecords only SELECTs (server/needs.py's
/// `for_member`): the Inbox and Needs you item by item (VEL-82). GetProfile (VEL-86's audit of core's conversations.py
/// `get_profile`: `member_row`, `member_posts` and `profile_stats`) only selects. GetAgent (VEL-105's audit of core's
/// typed/agents.py `GetAgent`: v1 agents.py's `agent_row` SELECT, `agent_pb` and `member_ids`, `linked`) only selects.
/// Every call with a token also stamps its last use (core's sign-in check), whatever the method. Anything not here is a
/// write.
pub const READS: &[&str] = &[
    "GetAgent",
    // the flatter board's reads (MB-827): core's typed/conversations.py `GetChannel`, `BrowseChannels`, `ListGroups` and
    // `ListChannelFiles` call server/v1/conversations.py `get_channel`, `browse_channels`, `list_groups` and
    // `list_channel_files`, whose own queries are SELECTs (a channel's presence, status lines and runs beside it)
    "BrowseChannels",
    "GetChannel",
    "ListChannelFiles",
    "ListGroups",
    "GetConfig",
    "GetFile",
    "GetMe",
    "GetPost",
    "GetProfile",
    "GetToday",
    "GetTrace",
    "GetWorkflow",
    "GetWorkflowLayout",
    "GetWorkflowSchema",
    "GetWorkspace",
    "ListChannels",
    // what "/" offers (VEL-83): core's commands.py `list_commands` only SELECTs (its listings of agents, machines,
    // folders and vault names)
    "ListCommands",
    "ListDevices",
    "ListEpics",
    "ListExtensions",
    "ListFilePosts",
    "ListFollows",
    "ListAsked",
    "ListInbox",
    "ListMachines",
    "ListMembers",
    "ListNeedRecords",
    "ListNeedsYou",
    "ListNodes",
    "ListNotes",
    "ListPanes",
    "ListPostPins",
    "ListPosts",
    "ListProjects",
    "ListSecrets",
    "ListTasks",
    "ListTerminals",
    "ListWorkflowEvents",
    "ListWorkflows",
    "SearchPosts",
    // Link to Task…'s suggestions (VEL-101): core's typed/posts.py `SuggestTasks` and server/post_tasks.py `suggest`
    // only SELECT (the post, its thread, the tasks near it) and ask the search service for meaning
    "SuggestTasks",
    // ---- VEL-105 step 1, dd-notify (dd/settings-parity): approvals and devices
    // Needs you's approvals (VEL-105): core's typed/approvals.py `ListApprovals` and `GetApproval` call
    // server/v1/approvals.py `list_approvals` and `get_approval`, which SELECT the person's own cards. Each card goes
    // through approvals.current as it's read, which ends one past its time (pending to expired, approved past its two
    // minutes to done): what its time already says, as GetTrace keeps its cache. No one's choice is made by reading.
    "ListApprovals",
    "GetApproval",
    // Settings › Account's apps signed in as you (VEL-105): typed/you.py `ListApps` calls server/v1/people.py
    // `list_apps`, which only SELECTs the person's own app tokens
    "ListApps",
    // ---- end of step 1
    //
    // ---- VEL-105 step 3, dd-security (dd/security-parity): machine keys and the vault
    // a vault item's page (VEL-105 step 3): core's typed/secrets.py `GetSecret` and server/v1/secrets.py `get_secret`
    // only SELECT (`item_row`, then vault.py's `items_out`, through the same `secrets_pb` as ListSecrets): names, who
    // can use it, machines and its log, never a value. Security's machine keys are ListMachines above (typed/nodes.py
    // `ListMachines`, server/v1/people.py `list_machines`: SELECTs of the keys and the devices nodes pinned)
    "GetSecret",
    // ---- end of step 3
    //
    // ---- VEL-105 step 7, dd-machines (dd/settings-machines): Machines' parts and their fixes' jobs
    // Settings › Machines (VEL-105 step 7): core's typed/nodes.py `ListHealth` calls server/v1/health.py `health`,
    // whose node_health.py `nodes` only SELECTs (node_health joined to machines), with what's latest from
    // extension_releases.py's `catalogue` and `versions` and upgrades.py's `pending` (SELECTs, and catalogue's
    // in-process cache of manifests); `health_pb` and `linked` SELECT the people named. A fix's job (VEL-105 step 7):
    // typed/jobs.py `GetJob` calls server/v1/jobs.py `get_job`, whose `job_row` only SELECTs, and `job_pb` SELECTs who
    // asked and which node took it. FixHealth and CheckHealth make jobs: writes.
    "ListHealth",
    "GetJob",
    // ---- end of step 7
];

/// The writes [`Writes::Thread`] lets through, when they land in its channel (Next's own name for it: VEL-186): by the
/// channel they name, or by their post's channel (asked of core first, with GetPost). A CreatePost names its channel, or
/// the post whose thread it goes in.
const BY_THREAD: &[&str] = &["CreatePost", "UpdateChannelReadState"];
const BY_POST: &[&str] = &["UpdateThreadReadState", "UpdatePost", "DeletePost", "CreateReaction", "DeleteReaction", "ClearNeedsYou", "AnswerDecision", "LinkPost", "UnlinkPost"];

/// The writes that make a reply's files (VEL-84; upload.rs): they name no thread, so [`Writes::Thread`] lets them through
/// only for a post in its thread ([`For::Thread`], [`crate::Client::call_for`]). `UploadBytes` is the plain PUT of an
/// upload's bytes (to core, or to the bucket's signed part), not a method of the API.
pub const FOR_A_POST: &[&str] = &["CreateUpload", "UploadBytes", "CompleteUpload", "CreateFile"];
/// A file's notes (VEL-84): they're on a file, not in a thread, so [`Writes::Thread`] lets them through only for a file
/// whose every post is in its thread (asked of core: ListFilePosts), and an UpdateNote only for a note core has on that
/// file ([`For::File`]; asked of core: ListNotes).
pub const BY_FILE: &[&str] = &["CreateNote", "UpdateNote"];

/// What a write that names no thread is for, said by its caller ([`crate::Client::call_for`]), so a client held to one
/// thread can tell whether it lands there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum For {
    /// nothing said: such a write goes only with every write allowed
    #[default]
    Nothing,
    /// the files of a post in this thread: their uploads, and the file made of them
    Thread(String),
    /// a note on this file
    File(String),
}

static PROCESS: OnceLock<Writes> = OnceLock::new();

/// Holds every client in this process to `writes` from now on, its own setting or not. Once only: a second lock, even
/// the same, is refused (Err: the one that holds), so nothing can loosen it.
pub fn lock_process(writes: Writes) -> Result<(), Writes> {
    PROCESS.set(writes).map_err(|_| PROCESS.get().cloned().unwrap_or_default())
}

/// What the process is held to; All until [`lock_process`].
pub fn process() -> Writes {
    PROCESS.get().cloned().unwrap_or_default()
}

/// The stricter of two: nothing beats a thread, which beats anything; two different threads are nothing.
pub fn stricter(a: &Writes, b: &Writes) -> Writes {
    match (a, b) {
        (Writes::None, _) | (_, Writes::None) => Writes::None,
        (Writes::Thread(x), Writes::Thread(y)) if x != y => Writes::None,
        (Writes::Thread(x), _) | (_, Writes::Thread(x)) => Writes::Thread(x.clone()),
        (Writes::All, Writes::All) => Writes::All,
    }
}

/// Why it wasn't sent, as the app shows it.
fn withheld(method: &str, writes: &Writes) -> Error {
    Error::Withheld(match writes {
        Writes::Thread(t) => format!("{method} not sent: Next writes only in {t}"),
        _ => format!("{method} not sent: Next is read-only"),
    })
}

/// The channel a request names (`{"channel": {"id"}}`).
fn channel_of(req: &Value) -> Option<&str> {
    req.pointer("/channel/id").and_then(Value::as_str)
}

/// The post whose thread a request goes in (`{"inThread": {"id"}}`).
fn in_thread_of(req: &Value) -> Option<&str> {
    req.pointer("/inThread/id").and_then(Value::as_str)
}

/// The channel core has a post in (GetPost).
fn posts_channel(post: &str, ask: &dyn Fn(&str, Value) -> Result<Value, Error>) -> Result<Option<String>, Error> {
    let got = ask("GetPost", json!({"post": {"id": post}}))?;
    Ok(got.pointer("/post/channel/id").and_then(Value::as_str).map(str::to_string))
}

/// The post a request names: its `post`, or the `decision` an answer names (AnswerDecision's is the post that asks it).
fn post_of(req: &Value) -> Option<&str> {
    req.pointer("/post/id").or_else(|| req.pointer("/decision/id")).and_then(Value::as_str)
}

/// Whether `method` with `req` may go out under `writes`, on a client signed in with `token`. `ask` reads a post's
/// thread from core (GetPost), for the writes that name only a post. Ok: send it; Err: it's withheld. The client calls
/// `check_for`; this is it with nothing said of what a write is for (the tests' shorthand).
#[cfg(test)]
pub fn check(
    writes: &Writes,
    method: &str,
    req: &Value,
    token: &str,
    ask: &dyn Fn(&str, Value) -> Result<Value, Error>,
) -> Result<(), Error> {
    check_for(writes, method, req, token, ask, &For::Nothing)
}

/// [`check`], with what the write is for when its request doesn't say (a reply's uploads, a note's file).
pub fn check_for(
    writes: &Writes,
    method: &str,
    req: &Value,
    token: &str,
    ask: &dyn Fn(&str, Value) -> Result<Value, Error>,
    what: &For,
) -> Result<(), Error> {
    if *writes == Writes::All || READS.contains(&method) {
        return Ok(());
    }
    // the trade of a pairing code for this app's own token: nothing is signed in to write with yet
    if method == "CreateApp" && token.is_empty() && req.get("grant").is_none() {
        return Ok(());
    }
    let Writes::Thread(only) = writes else { return Err(withheld(method, writes)) };
    let lands = if BY_THREAD.contains(&method) {
        match (channel_of(req), in_thread_of(req)) {
            (Some(c), None) => c == only.as_str(),
            (None, Some(post)) => posts_channel(post, ask)?.as_deref() == Some(only.as_str()),
            // neither, or both: not one place it plainly lands
            _ => false,
        }
    } else if BY_POST.contains(&method) {
        match post_of(req) {
            Some(post) => posts_channel(post, ask)?.as_deref() == Some(only.as_str()),
            None => false,
        }
    } else if FOR_A_POST.contains(&method) {
        *what == For::Thread(only.clone())
    } else if BY_FILE.contains(&method) {
        on_file_in(only, method, req, what, ask)?
    } else {
        false
    };
    if lands { Ok(()) } else { Err(withheld(method, writes)) }
}

/// Whether a note's write lands in `only`: its file (the request's, for a new note; the caller's, for a change, when core
/// has the note on it) is on at least one post, and every post it's on is in `only`. A file on more posts than one page
/// holds isn't one thread's.
fn on_file_in(only: &str, method: &str, req: &Value, what: &For, ask: &dyn Fn(&str, Value) -> Result<Value, Error>) -> Result<bool, Error> {
    let file = match (method, what) {
        ("CreateNote", _) => req.pointer("/file/id").and_then(Value::as_str).map(str::to_string),
        (_, For::File(f)) => Some(f.clone()),
        _ => None,
    };
    let Some(file) = file else { return Ok(false) };
    if method == "UpdateNote" {
        let Some(note) = req.pointer("/note/id").and_then(Value::as_str) else { return Ok(false) };
        let got = ask("ListNotes", json!({"file": {"id": file}, "page": {"limit": 500}}))?;
        let notes = got["notes"].as_array().cloned().unwrap_or_default();
        if !notes.iter().any(|n| n["id"] == note) {
            return Ok(false);
        }
    }
    let got = ask("ListFilePosts", json!({"file": {"id": file}, "page": {"limit": 50}}))?;
    let posts = got["filePosts"].as_array().cloned().unwrap_or_default();
    let more = got.pointer("/page/next").and_then(Value::as_str).is_some_and(|n| !n.is_empty());
    let channel = |p: &Value| p.pointer("/channel/id").or_else(|| p.pointer("/post/channel/id")).and_then(Value::as_str).map(str::to_string);
    Ok(!posts.is_empty() && !more && posts.iter().all(|p| channel(p).as_deref() == Some(only)))
}

/// Whether frames may go up the stream (a terminal's keys, a pane's edits): only with every write allowed.
pub fn frames(writes: &Writes) -> bool {
    *writes == Writes::All
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn no_ask(_: &str, _: Value) -> Result<Value, Error> {
        panic!("asked core")
    }

    fn is_withheld(r: Result<(), Error>) -> bool {
        matches!(r, Err(Error::Withheld(_)))
    }

    /// Every read Next makes is in READS and is a method of the API; nothing that writes is.
    #[test]
    fn the_reads_are_the_apis_and_none_of_them_writes() {
        for r in READS {
            assert!(crate::http::door_of(r).is_ok(), "{r} isn't a method of the API");
        }
        for w in ["TakeInbox", "UpdateChannelReadState", "UpdateThreadReadState", "CreatePost", "UpdatePost", "DeletePost", "OpenDm", "TestWorkflow", "CreateDevice", "RunCommand", "CreateJob",
            // answering a decision (VEL-83)
            "AnswerDecision", "SettleDecision",
            // Needs you's and the inbox's writes, beside the reads that list them (VEL-82)
            "ClearNeedsYou", "AcknowledgeNeedRecord", "DismissNeedRecord", "UpdateInboxReadState",
            // a post's task given or taken off (VEL-101)
            "LinkPost", "UnlinkPost",
            // a machine's part fixed, or every machine asked to check its parts (VEL-105 step 7): each makes jobs
            "FixHealth", "CheckHealth"] {
            assert!(!READS.contains(&w), "{w} writes");
        }
    }

    /// Read-only: a send, an edit and a delete are withheld, and so is a call that looks like a read but takes
    /// something (TakeInbox) or marks something (UpdateThreadReadState); reads go.
    #[test]
    fn read_only_withholds_every_write_and_lets_reads_go() {
        let w = Writes::None;
        let send = json!({"channel": {"id": "ch_1"}, "blocks": [{"text": {"markdown": "hi"}}]});
        assert!(is_withheld(check(&w, "CreatePost", &send, "tok", &no_ask)), "a send");
        assert!(is_withheld(check(&w, "UpdatePost", &json!({"post": {"id": "post_1"}}), "tok", &no_ask)), "an edit");
        assert!(is_withheld(check(&w, "DeletePost", &json!({"post": {"id": "post_1"}}), "tok", &no_ask)), "a delete");
        assert!(is_withheld(check(&w, "TakeInbox", &json!({}), "tok", &no_ask)), "looks like a read, takes the inbox");
        assert!(is_withheld(check(&w, "UpdateChannelReadState", &json!({"channel": {"id": "ch_1"}}), "tok", &no_ask)));
        assert!(is_withheld(check(&w, "NoSuchMethod", &json!({}), "tok", &no_ask)), "not named: a write");
        assert!(check(&w, "ListPosts", &json!({"channel": {"id": "ch_1"}}), "tok", &no_ask).is_ok());
        assert!(check(&w, "GetMe", &json!({}), "tok", &no_ask).is_ok());
        // Today is read (GetToday only reads), and what's done on it is a write
        assert!(check(&w, "GetToday", &json!({"tz": "Asia/Singapore"}), "tok", &no_ask).is_ok());
        // search is read (its search_impressions note is allowed: VEL-67)
        assert!(check(&w, "SearchPosts", &json!({"query": "release", "limit": 60}), "tok", &no_ask).is_ok());
        assert!(is_withheld(check(&w, "InputTodaySection", &json!({"todaySection": "todos"}), "tok", &no_ask)), "a todo ticked");
        let said = check(&w, "CreatePost", &send, "tok", &no_ask).unwrap_err().to_string();
        assert_eq!(said, "CreatePost not sent: Next is read-only");
    }

    /// A pairing code's trade for a token goes while read-only, and only with no token and no grant.
    #[test]
    fn only_a_pairing_with_no_token_goes_while_read_only() {
        let w = Writes::None;
        let pair = json!({"app": {"name": "Mac (Pointman Next)"}, "pairingCode": "abcdefgh"});
        assert!(check(&w, "CreateApp", &pair, "", &no_ask).is_ok());
        assert!(is_withheld(check(&w, "CreateApp", &pair, "tok", &no_ask)), "signed in already: a new app is a write");
        assert!(is_withheld(check(&w, "CreateApp", &json!({"app": {}, "grant": "jwt"}), "", &no_ask)));
    }

    /// One thread: its sends and its posts' edits go; another thread's, and every other write, are withheld.
    #[test]
    fn a_thread_lets_through_only_its_own_writes() {
        let w = Writes::Thread("ch_9".into());
        let asked = RefCell::new(vec![]);
        let ask = |m: &str, req: Value| -> Result<Value, Error> {
            asked.borrow_mut().push((m.to_string(), req.clone()));
            let thread = if req["post"]["id"] == "post_in" { "ch_9" } else { "ch_1" };
            Ok(json!({"post": {"id": req["post"]["id"], "channel": {"id": thread}}}))
        };
        assert!(check(&w, "CreatePost", &json!({"channel": {"id": "ch_9"}}), "tok", &ask).is_ok());
        assert!(is_withheld(check(&w, "CreatePost", &json!({"channel": {"id": "ch_1"}}), "tok", &ask)));
        assert!(is_withheld(check(&w, "CreatePost", &json!({}), "tok", &ask)), "no channel named");
        // a reply in a thread names its first post: it lands where that post is
        assert!(check(&w, "CreatePost", &json!({"inThread": {"id": "post_in"}}), "tok", &ask).is_ok());
        assert!(is_withheld(check(&w, "CreatePost", &json!({"inThread": {"id": "post_out"}}), "tok", &ask)), "a thread in another channel");
        assert!(is_withheld(check(&w, "CreatePost", &json!({"channel": {"id": "ch_9"}, "inThread": {"id": "post_out"}}), "tok", &ask)), "both named");
        // a thread read names its first post, as a post's writes do: only where core has that post
        assert!(check(&w, "UpdateThreadReadState", &json!({"post": {"id": "post_in"}}), "tok", &ask).is_ok());
        assert!(is_withheld(check(&w, "UpdateThreadReadState", &json!({"post": {"id": "post_out"}}), "tok", &ask)));
        assert!(is_withheld(check(&Writes::None, "UpdateThreadReadState", &json!({"post": {"id": "post_in"}}), "tok", &no_ask)));
        assert!(check(&w, "UpdatePost", &json!({"post": {"id": "post_in"}}), "tok", &ask).is_ok());
        assert!(is_withheld(check(&w, "DeletePost", &json!({"post": {"id": "post_out"}}), "tok", &ask)));
        assert!(asked.borrow().contains(&("GetPost".to_string(), json!({"post": {"id": "post_in"}}))));
        assert!(is_withheld(check(&w, "TakeInbox", &json!({}), "tok", &ask)));
        assert!(is_withheld(check(&w, "CreateTask", &json!({"channel": {"id": "ch_9"}}), "tok", &ask)), "only a post's writes");
        let said = check(&w, "CreatePost", &json!({"channel": {"id": "ch_1"}}), "tok", &ask).unwrap_err().to_string();
        assert_eq!(said, "CreatePost not sent: Next writes only in ch_9");
    }

    /// The Inbox and Needs you item by item (VEL-82): their four reads go read-only and in a scratch thread alike;
    /// acknowledging or dismissing a record and marking the inbox seen stay writes, withheld (taking a post off Needs
    /// you is a post's: clearing_needs_you_goes_only_for_a_post_in_the_thread).
    #[test]
    fn inbox_and_needs_you_items_are_read_and_their_marks_are_writes() {
        for w in [Writes::None, Writes::Thread("ch_43983".into())] {
            for read in ["ListInbox", "ListNeedsYou", "ListAsked", "ListNeedRecords"] {
                assert!(check(&w, read, &json!({}), "tok", &no_ask).is_ok(), "{read} under {w:?}");
            }
            assert!(is_withheld(check(&w, "AcknowledgeNeedRecord", &json!({"record": {"id": "a/b"}, "version": 1}), "tok", &no_ask)));
            assert!(is_withheld(check(&w, "DismissNeedRecord", &json!({"record": {"id": "a/b"}, "version": 1}), "tok", &no_ask)));
            assert!(is_withheld(check(&w, "UpdateInboxReadState", &json!({"through": {"id": "post_1"}}), "tok", &no_ask)));
        }
    }

    /// Taking a post off Needs you (ClearNeedsYou: a Needs you banner's Mark Complete and Dismiss, VEL-82) is a post's
    /// write: in a scratch thread it goes only for a post in it; read-only, never; with every write allowed, always.
    #[test]
    fn clearing_needs_you_goes_only_for_a_post_in_the_thread() {
        let w = Writes::Thread("ch_43983".into());
        let ask = |m: &str, req: Value| -> Result<Value, Error> {
            assert_eq!(m, "GetPost");
            let thread = if req["post"]["id"] == "post_in" { "ch_43983" } else { "ch_1" };
            Ok(json!({"post": {"id": req["post"]["id"], "channel": {"id": thread}}}))
        };
        let clear = |post: &str| json!({"post": {"id": post}, "reason": "REASON_DISMISSED"});
        assert!(check(&w, "ClearNeedsYou", &clear("post_in"), "tok", &ask).is_ok(), "a post in the scratch thread");
        assert!(is_withheld(check(&w, "ClearNeedsYou", &clear("post_out"), "tok", &ask)), "outside it");
        assert!(is_withheld(check(&w, "ClearNeedsYou", &json!({}), "tok", &ask)), "no post named");
        assert!(is_withheld(check(&Writes::None, "ClearNeedsYou", &clear("post_in"), "tok", &no_ask)), "read-only");
        assert!(check(&Writes::All, "ClearNeedsYou", &clear("post_out"), "tok", &no_ask).is_ok());
    }

    /// A reply's uploads and the file made of them name no thread: held to one, they go for a post in it, only.
    #[test]
    fn a_threads_uploads_go_for_its_posts_only() {
        let w = Writes::Thread("ch_43983".into());
        let here = For::Thread("ch_43983".into());
        for m in FOR_A_POST {
            assert!(check_for(&w, m, &json!({}), "tok", &no_ask, &here).is_ok(), "{m} for a post in ch_43983");
            assert!(is_withheld(check_for(&w, m, &json!({}), "tok", &no_ask, &For::Thread("ch_28818".into()))), "{m} elsewhere");
            assert!(is_withheld(check_for(&w, m, &json!({}), "tok", &no_ask, &For::Nothing)), "{m}, nothing said");
            assert!(is_withheld(check(&w, m, &json!({}), "tok", &no_ask)), "{m} by check");
            assert!(is_withheld(check_for(&Writes::None, m, &json!({}), "tok", &no_ask, &here)), "{m} read-only");
            assert!(check_for(&Writes::All, m, &json!({}), "tok", &no_ask, &For::Nothing).is_ok());
            assert!(!READS.contains(m));
        }
        for m in ["CreateUpload", "CompleteUpload", "CreateFile", "CreateNote", "UpdateNote"] {
            assert!(crate::http::door_of(m).is_ok(), "{m} is the API's");
        }
        let said = check_for(&w, "CreateUpload", &json!({}), "tok", &no_ask, &For::Thread("ch_1".into())).unwrap_err().to_string();
        assert_eq!(said, "CreateUpload not sent: Next writes only in ch_43983");
    }

    /// A note goes, held to one thread, when every post its file is on is there; a change, when core has the note on
    /// that file too.
    #[test]
    fn a_threads_notes_go_on_its_files_only() {
        let w = Writes::Thread("ch_43983".into());
        let asked = RefCell::new(vec![]);
        let ask = |m: &str, req: Value| -> Result<Value, Error> {
            asked.borrow_mut().push(m.to_string());
            let file = req["file"]["id"].as_str().unwrap_or("").to_string();
            Ok(match (m, file.as_str()) {
                ("ListNotes", "file_in") => json!({"notes": [{"id": "note_1"}]}),
                ("ListNotes", _) => json!({"notes": []}),
                ("ListFilePosts", "file_in") => json!({"filePosts": [{"post": {"id": "post_1"}, "channel": {"id": "ch_43983"}}]}),
                ("ListFilePosts", "file_both") => json!({"filePosts": [{"post": {"id": "post_1"}, "channel": {"id": "ch_43983"}},
                    {"post": {"id": "post_2", "channel": {"id": "ch_28818"}}}]}),
                ("ListFilePosts", "file_many") => json!({"filePosts": [{"post": {"id": "post_1"}, "channel": {"id": "ch_43983"}}], "page": {"next": "c2"}}),
                _ => json!({"filePosts": []}),
            })
        };
        let note = |f: &str| json!({"file": {"id": f}, "text": "Brighter here", "x": 0.5, "y": 0.5});
        assert!(check(&w, "CreateNote", &note("file_in"), "tok", &ask).is_ok(), "its file is only in ch_43983");
        assert!(is_withheld(check(&w, "CreateNote", &note("file_both"), "tok", &ask)), "it's in another thread too");
        assert!(is_withheld(check(&w, "CreateNote", &note("file_many"), "tok", &ask)), "on more posts than a page");
        assert!(is_withheld(check(&w, "CreateNote", &note("file_none"), "tok", &ask)), "on no post");
        assert!(is_withheld(check(&w, "CreateNote", &json!({"text": "x"}), "tok", &ask)), "no file named");
        let resolve = json!({"note": {"id": "note_1"}, "resolved": true});
        assert!(check_for(&w, "UpdateNote", &resolve, "tok", &ask, &For::File("file_in".into())).is_ok());
        assert!(is_withheld(check_for(&w, "UpdateNote", &resolve, "tok", &ask, &For::File("file_both".into()))), "not on it");
        assert!(is_withheld(check_for(&w, "UpdateNote", &json!({"note": {"id": "note_9"}, "resolved": true}), "tok", &ask, &For::File("file_in".into()))), "core hasn't that note on it");
        assert!(is_withheld(check(&w, "UpdateNote", &resolve, "tok", &ask)), "nothing said: withheld");
        assert!(is_withheld(check(&Writes::None, "CreateNote", &note("file_in"), "tok", &no_ask)), "read-only asks nothing");
        assert!(asked.borrow().contains(&"ListNotes".to_string()) && asked.borrow().contains(&"ListFilePosts".to_string()));
        let said = check(&w, "CreateNote", &note("file_both"), "tok", &ask).unwrap_err().to_string();
        assert_eq!(said, "CreateNote not sent: Next writes only in ch_43983");
    }

    /// VEL-83: an answer, an edit and a delete from a client held to one thread go only for that thread's posts (an
    /// answer by the decision it names, asked of core with GetPost); read-only, none go; the "/" list is a read.
    #[test]
    fn a_scratch_client_answers_edits_and_deletes_only_in_its_thread() {
        let w = Writes::Thread("ch_43983".into());
        let ask = |_: &str, req: Value| -> Result<Value, Error> {
            let thread = if req["post"]["id"] == "post_in" { "ch_43983" } else { "ch_28818" };
            Ok(json!({"post": {"id": req["post"]["id"], "channel": {"id": thread}}}))
        };
        let answer = |post: &str| json!({"decision": {"id": post}, "choice": 1});
        assert!(check(&w, "AnswerDecision", &answer("post_in"), "tok", &ask).is_ok(), "the scratch thread's decision");
        assert!(is_withheld(check(&w, "AnswerDecision", &answer("post_out"), "tok", &ask)), "another thread's decision");
        assert!(is_withheld(check(&w, "AnswerDecision", &json!({"choice": 1}), "tok", &ask)), "no decision named");
        let edit = |post: &str| json!({"post": {"id": post}, "blocks": [{"text": {"markdown": "fixed"}}]});
        assert!(check(&w, "UpdatePost", &edit("post_in"), "tok", &ask).is_ok());
        assert!(is_withheld(check(&w, "UpdatePost", &edit("post_out"), "tok", &ask)));
        assert!(check(&w, "DeletePost", &json!({"post": {"id": "post_in"}}), "tok", &ask).is_ok());
        assert!(is_withheld(check(&w, "DeletePost", &json!({"post": {"id": "post_out"}}), "tok", &ask)));
        let said = check(&w, "AnswerDecision", &answer("post_out"), "tok", &ask).unwrap_err().to_string();
        assert_eq!(said, "AnswerDecision not sent: Next writes only in ch_43983");
        for none in [Writes::None] {
            assert!(is_withheld(check(&none, "AnswerDecision", &answer("post_in"), "tok", &no_ask)), "read-only");
            assert!(check(&none, "ListCommands", &json!({}), "tok", &no_ask).is_ok(), "the / list is a read");
        }
    }

    /// VEL-101: a post's task given or taken off (LinkPost, UnlinkPost) from a client held to one thread goes only for
    /// that thread's posts (asked of core with GetPost); read-only, neither goes; core's suggestions are a read.
    #[test]
    fn a_scratch_client_links_a_posts_task_only_in_its_thread() {
        let w = Writes::Thread("ch_43983".into());
        let ask = |_: &str, req: Value| -> Result<Value, Error> {
            let thread = if req["post"]["id"] == "post_in" { "ch_43983" } else { "ch_28818" };
            Ok(json!({"post": {"id": req["post"]["id"], "channel": {"id": thread}}}))
        };
        let link = |post: &str| json!({"post": {"id": post}, "task": {"name": "VEL-12"}});
        for m in ["LinkPost", "UnlinkPost"] {
            assert!(check(&w, m, &link("post_in"), "tok", &ask).is_ok(), "{m} in the scratch thread");
            assert!(is_withheld(check(&w, m, &link("post_out"), "tok", &ask)), "{m} in another thread");
            assert!(is_withheld(check(&Writes::None, m, &link("post_in"), "tok", &no_ask)), "{m} read-only");
        }
        assert_eq!(check(&w, "LinkPost", &link("post_out"), "tok", &ask).unwrap_err().to_string(), "LinkPost not sent: Next writes only in ch_43983");
        assert!(check(&Writes::None, "SuggestTasks", &json!({"post": {"id": "post_out"}}), "tok", &no_ask).is_ok(), "a read");
    }

    #[test]
    fn the_stricter_of_two_wins() {
        let t = |s: &str| Writes::Thread(s.into());
        assert_eq!(stricter(&Writes::All, &Writes::All), Writes::All);
        assert_eq!(stricter(&Writes::All, &Writes::None), Writes::None);
        assert_eq!(stricter(&t("a"), &Writes::All), t("a"));
        assert_eq!(stricter(&Writes::All, &t("a")), t("a"));
        assert_eq!(stricter(&t("a"), &Writes::None), Writes::None);
        assert_eq!(stricter(&t("a"), &t("a")), t("a"));
        assert_eq!(stricter(&t("a"), &t("b")), Writes::None);
        assert!(frames(&Writes::All) && !frames(&Writes::None) && !frames(&t("a")));
    }

    // dd-panes
    /// The panes an agent arranges (VEL-85): reading this device's layout claims the one from before panes went per
    /// device for it (core's panes.layout_of `claim`), saving it changes the person's screen, and opening an
    /// extension's pane starts it on a machine. All three are writes: a scratch-only client sends none, whatever thread
    /// it names, and only a client let write everything sends them.
    #[test]
    fn the_layout_and_an_extensions_pane_are_writes_held_outside_all() {
        let scratch = Writes::Thread("ch_43983".into());
        let calls = [
            ("GetPaneLayout", json!({})),
            ("UpdatePaneLayout", json!({"version": 3, "windows": [{"tab": 0, "tabs": [{"root": {}}]}]})),
            ("CreatePane", json!({"extension": {"id": "linear"}, "open": "board", "target": {"project": "ALA"}, "context": {"thread": "ch_43983"}})),
        ];
        for (m, req) in &calls {
            assert!(crate::http::door_of(m).is_ok(), "{m} is a method of the API");
            assert!(!READS.contains(m), "{m} isn't a read");
            assert!(is_withheld(check(&scratch, m, req, "tok", &no_ask)), "{m} from a scratch-only client");
            assert!(is_withheld(check(&scratch, m, &json!({"channel": {"id": "ch_43983"}}), "tok", &no_ask)), "{m}, even naming the scratch thread");
            assert!(is_withheld(check(&Writes::None, m, req, "tok", &no_ask)), "{m} read-only");
            assert!(check(&Writes::All, m, req, "tok", &no_ask).is_ok(), "{m} with every write");
        }
    }

    // dd-tasks
    /// A task's first comment asks core for its thread (DiscussTask): a write, and one that makes a new thread, so only
    /// "all" lets it go; the scratch thread's lock withholds it whatever thread the request names.
    #[test]
    fn a_tasks_new_thread_goes_only_when_everything_may() {
        assert!(crate::http::door_of("DiscussTask").is_ok(), "a method of the API");
        assert!(!READS.contains(&"DiscussTask"), "it writes");
        let req = json!({"task": {"id": "task_40"}});
        assert!(check(&Writes::All, "DiscussTask", &req, "tok", &no_ask).is_ok());
        assert!(is_withheld(check(&Writes::None, "DiscussTask", &req, "tok", &no_ask)));
        let scratch = Writes::Thread("ch_43983".into());
        assert!(is_withheld(check(&scratch, "DiscussTask", &req, "tok", &no_ask)));
        let naming = json!({"task": {"id": "task_40"}, "channel": {"id": "ch_43983"}});
        assert!(is_withheld(check(&scratch, "DiscussTask", &naming, "tok", &no_ask)), "naming the scratch thread doesn't let it in");
        assert_eq!(check(&scratch, "DiscussTask", &req, "tok", &no_ask).unwrap_err().to_string(), "DiscussTask not sent: Next writes only in ch_43983");
        // someone's profile is a read: it goes while writes are held
        let profile = json!({"member": {"name": "velocity"}});
        assert!(check(&scratch, "GetProfile", &profile, "tok", &no_ask).is_ok());
        assert!(check(&Writes::None, "GetProfile", &profile, "tok", &no_ask).is_ok());
    }
}
