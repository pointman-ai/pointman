//! Answering a decision, your own posts' Edit… and Delete, and the "/" list, on core (VEL-83), as the Swift app does
//! them (BoardV1+Board.swift):
//!   - `answer`: AnswerDecision {decision, choice | text}. The card shows answered by you at once; core's answer brings
//!     the decision as it is now (put in its place) and your reply, which it posted in the thread (kept here at once).
//!   - `edit`: GetPost, then UpdatePost {post, blocks} with the first text block's words changed and the rest as core
//!     has them (Swift reads the post first too). The new words show at once; core's post takes their place.
//!   - `delete`: DeletePost {post}: gone at once from its thread and side thread, then the thread read again (Swift's
//!     `remove` loads it again). A 404 is gone all the same.
//!   - `commands`: ListCommands, read when first asked for and again when it's 30 s old (Swift's CommandSuggestions
//!     loads on "/" when its list is older than that: machines and agents come and go), the last list kept meanwhile.
//!
//! Each write goes on the writer in its turn (writes.rs). Until core answers it, a thread read again keeps showing what
//! the write made (`hold`): a reload whose answer left core before the write did doesn't put the old post back. One core
//! turns down is put back, unless it's been changed since, and its line ("Couldn't answer: …") waits in `take_refused`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use next_board::{Command, Post, pb, posts};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Work, not_found, send_work, words};
use crate::{Shared, State, Want, call, sides};

/// how old the "/" list may get before it's read again (CommandSuggestions' 30 s)
pub(crate) const COMMANDS_STALE: Duration = Duration::from_secs(30);

/// What a post shows while a write of it is out.
#[derive(Clone, Debug)]
enum Shown {
    Now(Post),
    Gone,
}

#[derive(Default)]
pub(crate) struct PostWrites {
    /// post id -> what the newest write of it out shows, with that write's number (only it lets go)
    held: HashMap<String, (u64, Shown)>,
    made: u64,
    /// core's "/" list and when it was read; None until it's first read
    commands: Option<(Vec<Command>, Instant)>,
    /// a read of it is out
    reading: bool,
}

impl PostWrites {
    fn hold(&mut self, post: &str, shown: Shown) -> u64 {
        self.made += 1;
        self.held.insert(post.to_string(), (self.made, shown));
        self.made
    }

    fn release(&mut self, post: &str, write: u64) {
        if self.held.get(post).is_some_and(|(n, _)| *n == write) {
            self.held.remove(post);
        }
    }
}

/// A thread's posts just read from core, with what the writes still out show in place of theirs (posts_of).
pub(crate) fn overlay(st: &State, posts: &mut Vec<Post>) {
    if st.post_writes.held.is_empty() {
        return;
    }
    posts.retain(|p| !matches!(st.post_writes.held.get(&p.id), Some((_, Shown::Gone))));
    for p in posts.iter_mut() {
        if let Some((_, Shown::Now(now))) = st.post_writes.held.get(&p.id) {
            *p = now.clone();
        }
    }
}

fn me_ref(st: &State) -> pb::MemberRef {
    pb::MemberRef { id: st.me_id.clone(), name: st.me.clone(), ..Default::default() }
}

/// The post as it's shown here, and its thread: the main stream's, else a side thread's.
pub(crate) fn find(st: &State, post: &str) -> Option<(String, Post)> {
    st.posts
        .iter()
        .find_map(|(t, ps)| ps.iter().find(|p| p.id == post).map(|p| (t.clone(), p.clone())))
        .or_else(|| st.sides.values().find_map(|s| s.posts.iter().find(|p| p.id == post).map(|p| (s.thread.clone(), p.clone()))))
}

/// `post` shown as `now` (None: gone) wherever it's shown: the main stream, the side threads it's in.
pub(crate) fn show(st: &mut State, post: &str, now: Option<&Post>) {
    let st = &mut *st;
    for list in st.posts.values_mut().chain(st.sides.values_mut().map(|s| &mut s.posts)) {
        if let Some(i) = list.iter().position(|p| p.id == post) {
            match now {
                Some(p) => Arc::make_mut(list)[i] = p.clone(),
                None => {
                    Arc::make_mut(list).remove(i);
                }
            }
        }
    }
}

/// Whether the post is still shown as a write left it.
fn still(st: &State, post: &str, made: &Post) -> bool {
    find(st, post).is_some_and(|(_, p)| p == *made)
}

/// Whether the post asks a session's question (answered on its machine, not in its thread).
pub(crate) fn is_question(shared: &Shared, post: &str) -> bool {
    use next_board::pb::__buffa::oneof::ask::Kind;
    find(&shared.state.lock().unwrap(), post).is_some_and(|(_, p)| matches!(posts::ask_of(&p).and_then(|a| a.kind.as_ref()), Some(Kind::Question(_))))
}

/// Its thread, for the board's lock (`LiveBoard::withheld`): the main stream's or a side thread's.
pub(crate) fn thread_of(shared: &Shared, post: &str) -> Option<String> {
    find(&shared.state.lock().unwrap(), post).map(|(t, _)| t)
}

/// MB-944: the post as core has it, read again after core turned an answer down (the writer's thread fills it, the
/// refusal reads it)
type Fresh = Arc<std::sync::Mutex<Option<Post>>>;

fn read_again(c: &Client, post: &str, into: &Fresh) {
    let got: Result<pb::GetPostResponse, String> = call(c, "GetPost", json!({"post": {"id": post}}));
    *into.lock().unwrap() = got.ok().and_then(|g| g.post.into_option());
}

/// MB-944: an answer, approval or decline core turned down. The card shows the ask as core has it now (read again),
/// else as it was before the tap, and says why in place: closed first (the tap lost the race), else core's words.
/// Before, it went back to open with the reason only on the status line, so the tap looked lost.
fn turned_down(st: &mut State, post: &str, made: &Post, was: &Post, fresh: &Fresh, refused: &str, e: &str) -> String {
    // (only a post that still asks something stands for it: anything else core says, the card goes back as it was)
    let now = fresh.lock().unwrap().take().filter(|p| posts::ask_of(p).is_some());
    let closed = now.as_ref().and_then(posts::ask_of).is_some_and(|a| a.state != pb::ask::State::STATE_OPEN);
    let line = if closed { posts::ANSWER_LATE.to_string() } else { format!("{refused}: {}", words(e)) };
    if still(st, post, made) {
        show(st, post, Some(now.as_ref().unwrap_or(was)));
    }
    st.asks_refused.insert(post.to_string(), line.clone());
    line
}

pub(crate) fn answer(shared: &Arc<Shared>, client: &Client, post: &str, choice: Option<i32>, text: Option<&str>) -> Result<(), String> {
    // a session's question: its option's key, signed (`answer_question`)
    let question = {
        let st = shared.state.lock().unwrap();
        find(&st, post).and_then(|(_, p)| choice.and_then(|n| posts::question_answer(&p, n, &st.nodes)))
    };
    if let Some(q) = question {
        return answer_question(shared, client, post, q);
    }
    let (was, now, write) = {
        let mut st = shared.state.lock().unwrap();
        let me = me_ref(&st);
        let (_, was) = find(&st, post).ok_or("That post isn't loaded here")?;
        let now = posts::answered(&was, choice, text, &me).ok_or_else(|| posts::why_not(&was))?;
        // MB-944: a new try clears what the last was told (shipwright [70394]); a refusal says it again
        st.asks_refused.remove(post);
        show(&mut st, post, Some(&now));
        let write = st.post_writes.hold(post, Shown::Now(now.clone()));
        (was, now, write)
    };
    shared.changed();
    let req = posts::answer_request(post, choice, text);
    let (p1, p2, made) = (post.to_string(), post.to_string(), now);
    let fresh = Fresh::default();
    let got = fresh.clone();
    let id = post.to_string();
    send_work(shared, client, Work::Run {
        // your reply core posted, kept at once (its post.created may come first or after: kept once)
        run: Box::new(move |s, c| {
            let v: Value = call(c, "AnswerDecision", req).inspect_err(|_| read_again(c, &id, &fresh))?;
            if let Some(reply) = serde_json::from_value::<pb::AnswerDecisionResponse>(v.clone()).ok().and_then(|r| r.reply.into_option()) {
                sides::keep(s, reply, None);
            }
            Ok(v)
        }),
        back: Box::new(move |st, e| {
            st.post_writes.release(&p1, write);
            Some(turned_down(st, &p1, &made, &was, &got, posts::ANSWER_REFUSED, e))
        }),
        took: Box::new(move |st, v| {
            st.post_writes.release(&p2, write);
            let Ok(r) = serde_json::from_value::<pb::AnswerDecisionResponse>(v) else { return };
            let Some(ask) = r.ask.into_option() else { return };
            if let Some((_, cur)) = find(st, &p2) {
                show(st, &p2, Some(&posts::with_ask(&cur, ask)));
            }
        }),
    });
    Ok(())
}

/// This Mac's device key while it's in (your machines take what it signs); None: there's none to sign with.
pub(crate) fn signer(shared: &Shared) -> Option<next_device::DeviceKey> {
    matches!(*shared.device.lock().unwrap(), Some(next_board::DeviceState::In)).then(|| shared.key.lock().unwrap().clone()).flatten()
}

/// The workspace calls are made in (GetMe's first), which a signature names.
fn workspace(client: &Client) -> Result<String, String> {
    let me: Value = call(client, "GetMe", json!({}))?;
    me["me"]["workspaces"][0]["id"].as_str().filter(|w| !w.is_empty()).map(str::to_string).ok_or_else(|| "You're in no workspace here.".into())
}

/// `fields` signed by `key` for `machine` in the caller's workspace, as a request carries it (SignedPayload.make).
fn sign(client: &Client, key: &next_device::DeviceKey, machine: &str, fields: &[(&str, Value)]) -> Result<Value, String> {
    let ws = workspace(client)?;
    let payload = next_device::payload(&ws, Some(machine), fields, next_device::now(), &next_device::nonce());
    Ok(key.sign(&payload).map_err(|e| e.to_string())?.json())
}

/// A session's question answered with an option's key (AnswerQuestion, Swift's QuestionCard): signed by this Mac's
/// device when it's in and the question names its pane and machine, else unsigned, as Swift's. Shown answered with
/// the option's words at once; one core turns down goes back, saying why.
fn answer_question(shared: &Arc<Shared>, client: &Client, post: &str, q: posts::QuestionAnswer) -> Result<(), String> {
    let (was, made, write) = {
        let mut st = shared.state.lock().unwrap();
        let me = me_ref(&st);
        let (_, was) = find(&st, post).ok_or("That post isn't loaded here")?;
        let made = posts::decided(&was, true, Some(&q.label), &me).ok_or_else(|| posts::why_not(&was))?;
        // MB-944: a new try clears what the last was told (shipwright [70394]); a refusal says it again
        st.asks_refused.remove(post);
        show(&mut st, post, Some(&made));
        let write = st.post_writes.hold(post, Shown::Now(made.clone()));
        (was, made, write)
    };
    shared.changed();
    let key = signer(shared);
    let (p1, p2, id) = (post.to_string(), post.to_string(), post.to_string());
    let fresh = Fresh::default();
    let got = fresh.clone();
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let signed = match (&key, &q.machine, &q.pane) {
                (Some(k), Some(m), Some(_)) => Some(sign(c, k, m, &posts::answer_fields(&q))?),
                _ => None,
            };
            call(c, "AnswerQuestion", posts::question_request(&q, signed)).inspect_err(|_| read_again(c, &id, &fresh))
        }),
        back: Box::new(move |st, e| {
            st.post_writes.release(&p1, write);
            Some(turned_down(st, &p1, &made, &was, &got, posts::ANSWER_REFUSED, e))
        }),
        took: Box::new(move |st, _| st.post_writes.release(&p2, write)),
    });
    Ok(())
}

/// A permission card's Approve (ApprovePermission, `permission.add` signed by this Mac's device) or Not now
/// (DeclinePermission, unsigned), as Swift's PermissionCard. Approve with no device that's in changes nothing and says
/// so. Shown decided at once; core's `permission.updated` brings how it went (added, or the node's refusal).
pub(crate) fn decide(shared: &Arc<Shared>, client: &Client, post: &str, approve: bool) -> Result<(), String> {
    let key = signer(shared);
    if approve && key.is_none() {
        return Err(posts::NO_KEY.into());
    }
    let (was, made, write, perm, machine) = {
        let mut st = shared.state.lock().unwrap();
        let me = me_ref(&st);
        let (_, was) = find(&st, post).ok_or("That post isn't loaded here")?;
        let perm = posts::open_permission(&was).ok_or_else(|| posts::why_not(&was))?;
        let made = posts::decided(&was, approve, None, &me).ok_or_else(|| posts::why_not(&was))?;
        // MB-944: a new try clears what the last was told (shipwright [70394]); a refusal says it again
        st.asks_refused.remove(post);
        show(&mut st, post, Some(&made));
        let write = st.post_writes.hold(post, Shown::Now(made.clone()));
        let machine = posts::machine_name(perm.machine.as_option(), &st.nodes).unwrap_or_default();
        (was, made, write, perm, machine)
    };
    shared.changed();
    // VEL-105: Approve asks the owner first (Touch ID or the password), as approvals and Let in do; Not now doesn't
    let reason = format!("let {} allow {} in {}", if machine.is_empty() { "a machine" } else { machine.as_str() }, perm.rule, perm.file);
    let (p0, was0, made0) = (post.to_string(), was.clone(), made.clone());
    let (p1, p2, id) = (post.to_string(), post.to_string(), post.to_string());
    let fresh = Fresh::default();
    let got = fresh.clone();
    let work = Work::Run {
        run: Box::new(move |_, c| {
            match key.filter(|_| approve) {
                Some(k) => {
                    if machine.is_empty() {
                        return Err("the card doesn't say which machine it's for".into());
                    }
                    let signed = sign(c, &k, &machine, &posts::approve_fields(&perm))?;
                    call(c, "ApprovePermission", posts::permission_request(&perm, Some(signed)))
                }
                None => call(c, "DeclinePermission", posts::permission_request(&perm, None)),
            }
            .inspect_err(|_| read_again(c, &id, &fresh))
        }),
        back: Box::new(move |st, e| {
            st.post_writes.release(&p1, write);
            Some(turned_down(st, &p1, &made, &was, &got, if approve { posts::APPROVE_REFUSED } else { posts::DECLINE_REFUSED }, e))
        }),
        took: Box::new(move |st, _| st.post_writes.release(&p2, write)),
    };
    if !approve {
        send_work(shared, client, work);
        return Ok(());
    }
    let check = crate::approvals::check_of(&shared.state.lock().unwrap());
    let (shared, client) = (shared.clone(), client.clone());
    std::thread::Builder::new()
        .name("permission-check".into())
        .spawn(move || match check(reason.as_str()) {
            Ok(()) => send_work(&shared, &client, work),
            // cancelled or failed: nothing signed, nothing sent, the card open again
            Err(why) => {
                let mut st = shared.state.lock().unwrap();
                st.post_writes.release(&p0, write);
                if still(&st, &p0, &made0) {
                    show(&mut st, &p0, Some(&was0));
                }
                st.refused.push(format!("{}: {why}", posts::APPROVE_REFUSED));
                drop(st);
                shared.changed();
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn edit(shared: &Arc<Shared>, client: &Client, post: &str, text: &str) -> Result<(), String> {
    let (was, now, write) = {
        let mut st = shared.state.lock().unwrap();
        let (_, was) = find(&st, post).ok_or("That post isn't loaded here")?;
        if !posts::is_mine(&was, &st.me, Some(&st.me_id)) {
            return Err("You can only edit your own posts".into());
        }
        let now = posts::edited(&was, text);
        show(&mut st, post, Some(&now));
        let write = st.post_writes.hold(post, Shown::Now(now.clone()));
        (was, now, write)
    };
    shared.changed();
    let (id, p1, p2, words_now, made, made2) = (post.to_string(), post.to_string(), post.to_string(), text.to_string(), now.clone(), now);
    send_work(shared, client, Work::Run {
        // the post as core has it (Swift's `edit` reads it first): its other blocks kept as they are there
        run: Box::new(move |_, c| {
            let got: pb::GetPostResponse = call(c, "GetPost", json!({"post": {"id": id}}))?;
            let fresh = got.post.into_option().ok_or("That post is gone")?;
            call(c, "UpdatePost", posts::edit_request(&posts::edited(&fresh, &words_now)))
        }),
        back: Box::new(move |st, e| {
            st.post_writes.release(&p1, write);
            if still(st, &p1, &made) {
                show(st, &p1, Some(&was));
            }
            Some(format!("{}: {}", posts::EDIT_REFUSED, words(e)))
        }),
        took: Box::new(move |st, v| {
            st.post_writes.release(&p2, write);
            let Some(post) = serde_json::from_value::<pb::UpdatePostResponse>(v).ok().and_then(|r| r.post.into_option()) else { return };
            if still(st, &p2, &made2) {
                show(st, &p2, Some(&post));
            }
        }),
    });
    Ok(())
}

pub(crate) fn delete(shared: &Arc<Shared>, client: &Client, post: &str) -> Result<(), String> {
    let (thread, was, write, places) = {
        let mut st = shared.state.lock().unwrap();
        let (thread, was) = find(&st, post).ok_or("That post isn't loaded here")?;
        if !posts::is_mine(&was, &st.me, Some(&st.me_id)) {
            return Err("You can only delete your own posts".into());
        }
        let places = places_of(&st, post);
        show(&mut st, post, None);
        let write = st.post_writes.hold(post, Shown::Gone);
        (thread, was, write, places)
    };
    shared.changed();
    let (id, p1, p2) = (post.to_string(), post.to_string(), post.to_string());
    send_work(shared, client, Work::Run {
        run: Box::new(move |s, c| {
            let done: Result<Value, String> = call(c, "DeletePost", posts::delete_request(&id));
            match done {
                // gone already: gone all the same
                Err(e) if not_found(&e) => {}
                Err(e) => return Err(e),
                Ok(_) => {}
            }
            // its thread read again, as Swift's `remove` loads it (an earlier post's replies, the side line)
            s.want(Want::Posts(thread));
            Ok(json!({}))
        }),
        back: Box::new(move |st, e| {
            st.post_writes.release(&p1, write);
            put_back(st, &p1, &was, &places);
            Some(format!("{}: {}", posts::REMOVE_REFUSED, words(e)))
        }),
        took: Box::new(move |st, _| st.post_writes.release(&p2, write)),
    });
    Ok(())
}

/// Where a post is shown: each list (a thread's main stream by its id, a side thread by its root) and its place there.
#[derive(Clone, Debug)]
enum Place {
    Thread(String, usize),
    Side(String, usize),
}

fn places_of(st: &State, post: &str) -> Vec<Place> {
    let mut out = vec![];
    for (t, ps) in &st.posts {
        if let Some(i) = ps.iter().position(|p| p.id == post) {
            out.push(Place::Thread(t.clone(), i));
        }
    }
    for (root, s) in &st.sides {
        if let Some(i) = s.posts.iter().position(|p| p.id == post) {
            out.push(Place::Side(root.clone(), i));
        }
    }
    out
}

/// A deletion core turned down: the post back where it was, unless it's there again already (a reload).
fn put_back(st: &mut State, post: &str, was: &Post, places: &[Place]) {
    for place in places {
        let (list, i) = match place {
            Place::Thread(t, i) => (st.posts.get_mut(t), *i),
            Place::Side(r, i) => (st.sides.get_mut(r).map(|s| &mut s.posts), *i),
        };
        let Some(list) = list else { continue };
        if !list.iter().any(|p| p.id == post) {
            let at = i.min(list.len());
            Arc::make_mut(list).insert(at, was.clone());
        }
    }
}

/// The "/" list core last gave, read again when it's older than 30 s (or never read): what's here meanwhile, and
/// nothing before core's first answer (not the fixture's, which a real board doesn't have).
pub(crate) fn commands(shared: &Arc<Shared>, client: &Client) -> Vec<Command> {
    let (list, stale) = {
        let st = shared.state.lock().unwrap();
        match &st.post_writes.commands {
            Some((l, at)) => (l.clone(), at.elapsed() >= COMMANDS_STALE),
            None => (vec![], true),
        }
    };
    if stale {
        read_commands(shared, client);
    }
    list
}

/// Reads the "/" list in the background, once at a time; the board's version goes up when it's in. One that fails keeps
/// the last list (and is tried again when next asked for, after 30 s).
pub(crate) fn read_commands(shared: &Arc<Shared>, client: &Client) {
    {
        let mut st = shared.state.lock().unwrap();
        if std::mem::replace(&mut st.post_writes.reading, true) {
            return;
        }
    }
    let (s, c) = (shared.clone(), client.clone());
    let spawned = std::thread::Builder::new().name("live-commands".into()).spawn(move || {
        let got: Result<pb::ListCommandsResponse, String> = call(&c, "ListCommands", json!({}));
        let mut st = s.state.lock().unwrap();
        st.post_writes.reading = false;
        let list = match got {
            Ok(r) => r.commands,
            Err(_) => st.post_writes.commands.take().map(|(l, _)| l).unwrap_or_default(),
        };
        st.post_writes.commands = Some((list, Instant::now()));
        drop(st);
        s.changed();
    });
    if spawned.is_err() {
        shared.state.lock().unwrap().post_writes.reading = false;
    }
}

/// The client's lock alone, the board's left as it is (tests: each lock holds without the other).
#[cfg(test)]
impl crate::LiveBoard {
    pub(crate) fn with_client_lock_only(mut self, writes: pointman_client::Writes) -> crate::LiveBoard {
        self.client = self.client.clone().with_writes(writes);
        self
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use next_board::{Board, posts as rules};
    use pointman_client::Writes;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// What the stand-in core has been told, and how it answers.
    #[derive(Default)]
    struct Core {
        /// writes turned down (422)
        refuse: AtomicBool,
        /// core's decision answered (after an AnswerDecision it took): ListPosts says so
        answered: AtomicBool,
        /// post_3 deleted on core
        deleted: AtomicBool,
        /// post_3's words on core
        words: Mutex<String>,
        /// ListCommands' answers so far
        listed: AtomicUsize,
        /// each write's answer held this long (to see it shown before core answers)
        slow_ms: AtomicUsize,
        /// MB-944: post_1's decision closed on core (GONE) before an answer: answers are turned down, GetPost says so
        gone: AtomicBool,
    }

    /// A stand-in core: thread thr_9 (#pm-velocity) with velocity's decision post_1 (two options), velocity's post_2 and
    /// your post_3 ("first try", then a chart block of core's own).
    fn core(c: Arc<Core>) -> (String, next_device::stand_in::Seen) {
        *c.words.lock().unwrap() = "first try".into();
        // each call on a thread of its own, as a real core: a reload is answered while a write is still out
        next_device::stand_in::core_parallel(move |method, path, body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let decision = |answered: bool| {
                let mut ask = json!({"state": "STATE_OPEN", "asker": {"id": "mem_5", "name": "velocity"}, "decides": [{"id": "mem_1", "name": "james"}],
                    "choice": {"options": ["Install now", "Wait for 23:30"], "pick": 1}});
                if answered {
                    ask["state"] = json!("STATE_ANSWERED");
                    ask["answer"] = json!({"by": {"id": "mem_1", "name": "james"}, "choice": 1, "text": "Install now", "how": "HOW_ANSWER",
                        "post": {"id": "post_4"}});
                }
                json!({"id": "post_1", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"},
                    "blocks": [{"text": {"markdown": "May I?"}}, {"ask": ask}]})
            };
            let mine = |words: &str| json!({"id": "post_3", "thread": {"id": "thr_9"}, "author": {"id": "mem_1", "name": "james"},
                "blocks": [{"text": {"markdown": words}}, {"chart": {"type": "TYPE_STAT", "title": "Tests"}}]});
            let refused = || (422, json!({"error": {"code": "invalid_request", "message": "not today"}}));
            let write = |c: &Core| {
                std::thread::sleep(Duration::from_millis(c.slow_ms.load(Ordering::SeqCst) as u64));
                c.refuse.load(Ordering::SeqCst)
            };
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]})),
                ("GET", "/v1/workspaces/ws_1/threads") => (200, json!({"threads": [{"id": "thr_9", "title": "Planning", "channel": {"id": "ch_2"}}]})),
                ("GET", "/v1/workspaces/ws_1/posts") => {
                    let mut posts = vec![decision(c.answered.load(Ordering::SeqCst)),
                        json!({"id": "post_2", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "second"}}]})];
                    if !c.deleted.load(Ordering::SeqCst) {
                        posts.push(mine(c.words.lock().unwrap().as_str()));
                    }
                    // newest first, as ListPosts with ORDER_NEWEST
                    posts.reverse();
                    (200, json!({"posts": posts}))
                }
                ("GET", "/v1/workspaces/ws_1/commands") => {
                    let n = c.listed.fetch_add(1, Ordering::SeqCst);
                    let name = if n == 0 { "spawn" } else { "despawn" };
                    (200, json!({"commands": [{"name": name, "usage": format!("/{name} <agent>"), "summary": "core's own"}, {"name": "pin", "usage": "/pin", "summary": "Pin"}]}))
                }
                ("GET", "/v1/workspaces/ws_1/posts/post_3") => (200, json!({"post": mine(c.words.lock().unwrap().as_str())})),
                ("GET", "/v1/workspaces/ws_1/posts/post_1") if c.gone.load(Ordering::SeqCst) => {
                    let mut d = decision(false);
                    d["blocks"][1]["ask"]["state"] = json!("STATE_GONE");
                    (200, json!({"post": d}))
                }
                ("GET", r) if r.starts_with("/v1/workspaces/ws_1/posts/post_") => {
                    let post = r.rsplit('/').next().unwrap_or_default();
                    (200, json!({"post": {"id": post, "thread": {"id": "thr_9"}}}))
                }
                ("POST", r) if r.contains("/decisions/") => {
                    if c.gone.load(Ordering::SeqCst) {
                        return (409, json!({"error": {"code": "failed_precondition", "message": "this decision is closed"}}));
                    }
                    if write(c.as_ref()) {
                        return refused();
                    }
                    c.answered.store(true, Ordering::SeqCst);
                    (200, json!({"ask": decision(true)["blocks"][1]["ask"].clone(),
                        "reply": {"id": "post_4", "thread": {"id": "thr_9"}, "author": {"id": "mem_1", "name": "james"}, "replyTo": {"id": "post_1"},
                            "blocks": [{"text": {"markdown": "Install now"}}]}}))
                }
                ("PATCH", "/v1/workspaces/ws_1/posts/post_3") => {
                    if write(c.as_ref()) {
                        return refused();
                    }
                    let words = body["blocks"][0]["text"]["markdown"].as_str().unwrap_or_default().to_string();
                    *c.words.lock().unwrap() = words.clone();
                    let mut p = mine(&words);
                    p["editedAt"] = json!("2026-11-10T15:00:00Z");
                    (200, json!({"post": p}))
                }
                ("DELETE", "/v1/workspaces/ws_1/posts/post_3") => {
                    if write(c.as_ref()) {
                        return refused();
                    }
                    c.deleted.store(true, Ordering::SeqCst);
                    (200, json!({}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    fn board_with(writes: Writes) -> (LiveBoard, next_device::stand_in::Seen, Arc<Core>) {
        let c = Arc::new(Core::default());
        let (url, seen) = core(c.clone());
        let b = LiveBoard::open(&url, "tok").with_writes(writes);
        until("the first load", || b.loaded());
        b.threads("ch_2");
        until("the channel's threads", || b.threads("ch_2").len() == 1);
        b.posts("thr_9");
        until("the thread's posts", || b.posts("thr_9").len() == 3);
        (b, seen, c)
    }

    fn board() -> (LiveBoard, next_device::stand_in::Seen, Arc<Core>) {
        board_with(Writes::All)
    }

    fn post(b: &LiveBoard, id: &str) -> Option<next_board::Post> {
        b.posts("thr_9").into_iter().find(|p| p.id == id)
    }

    const OPEN: i32 = 1;
    const ANSWERED: i32 = 2;

    /// the decision's state as the board shows it
    fn state(b: &LiveBoard, id: &str) -> Option<i32> {
        post(b, id).and_then(|p| rules::ask_of(&p).map(|a| a.state.to_i32()))
    }

    /// the thread read again from core, now (what a refresh does), waiting for its answer
    fn reload(b: &LiveBoard) {
        crate::posts_of(&b.shared, &b.client, "thr_9").unwrap();
        b.shared.changed();
    }

    /// VEL-83: a decision's option tapped shows answered by you at once, goes to core as Swift's AnswerDecision (the
    /// decision's post in the path and body, the option from 1), your reply core posted is kept, and core's decision
    /// takes the card's place. Read again (a refresh), it stays answered. Next once dropped the tap.
    #[test]
    fn an_answer_shows_at_once_goes_to_core_as_swifts_and_stays_answered_on_refresh() {
        let (mut b, seen, c) = board();
        c.slow_ms.store(300, Ordering::SeqCst);
        assert_eq!(state(&b, "post_1"), Some(OPEN));
        b.answer_ask("post_1", Some(1), None).unwrap();
        assert_eq!(state(&b, "post_1"), Some(ANSWERED), "at once");
        let shown = post(&b, "post_1").unwrap();
        let ans = rules::ask_of(&shown).unwrap().answer.as_option().unwrap().clone();
        assert_eq!((ans.choice, ans.text.as_deref(), ans.by.as_option().unwrap().id.as_str()), (Some(1), Some("Install now"), "mem_1"));
        // a refresh while core hasn't answered yet (it says open still): shown answered
        reload(&b);
        assert!(!c.answered.load(Ordering::SeqCst), "core hadn't taken it yet");
        assert_eq!(state(&b, "post_1"), Some(ANSWERED), "held while it's out");
        until("AnswerDecision", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!(m, "POST");
        assert!(path.starts_with("/v1/workspaces/ws_1/decisions/post_1"), "{path}");
        assert_eq!((body["decision"]["id"].clone(), body["choice"].clone()), (json!("post_1"), json!(1)));
        until("your reply, kept", || post(&b, "post_4").is_some());
        let core_said = || post(&b, "post_1").and_then(|p| rules::ask_of(&p).and_then(|a| a.answer.as_option().and_then(|x| x.post.as_option().map(|p| p.id.clone()))));
        until("core's decision in its place", || core_said() == Some("post_4".into()));
        // read again from core: answered there too
        reload(&b);
        assert_eq!(state(&b, "post_1"), Some(ANSWERED), "on refresh");
        assert!(b.answer_ask("post_1", Some(2), None).is_err(), "answered: nothing sent");
        assert_eq!(writes(&seen).len(), 1);
        assert!(b.take_refused().is_empty());
    }

    /// One core turns down goes back to open, saying why in core's words.
    #[test]
    fn an_answer_core_turns_down_goes_back_open_saying_why() {
        let (mut b, seen, c) = board();
        c.refuse.store(true, Ordering::SeqCst);
        b.answer_ask("post_1", Some(2), None).unwrap();
        assert_eq!(state(&b, "post_1"), Some(ANSWERED), "at once");
        until("put back", || state(&b, "post_1") == Some(OPEN));
        assert_eq!(writes(&seen).len(), 1);
        let lines = b.take_refused();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("Couldn't answer: ") && lines[0].contains("not today"), "{lines:?}");
        assert!(post(&b, "post_4").is_none(), "no reply");
    }

    /// MB-944: an answer that loses the race with the decision's close: core turns it down, the card shows the
    /// decision as core has it now (read again: gone, not open again) and says on it that the answer didn't go.
    #[test]
    fn an_answer_to_a_decision_that_closed_first_shows_it_closed_and_says_so() {
        let (mut b, _, c) = board();
        c.gone.store(true, Ordering::SeqCst);
        assert_eq!(b.answer_refused("post_1"), None);
        b.answer_ask("post_1", Some(1), None).unwrap();
        until("core's word", || b.answer_refused("post_1").is_some());
        assert_eq!(b.answer_refused("post_1").as_deref(), Some(rules::ANSWER_LATE), "said on its card");
        assert_eq!(state(&b, "post_1"), Some(5), "gone, as core has it: not back to open");
        assert_eq!(b.take_refused(), vec![rules::ANSWER_LATE.to_string()], "and on the status line");
        assert!(post(&b, "post_4").is_none(), "no reply");
    }

    /// MB-944 (shipwright [70394]): an answer turned down for another reason, then tapped again and taken: the card
    /// says nothing turned down any more. Before, its "Couldn't answer" line stayed until Next restarted.
    #[test]
    fn an_answer_that_goes_after_one_turned_down_leaves_no_turned_down_line() {
        let (mut b, _, c) = board();
        c.refuse.store(true, Ordering::SeqCst);
        b.answer_ask("post_1", Some(1), None).unwrap();
        until("turned down", || b.answer_refused("post_1").is_some());
        assert!(b.answer_refused("post_1").unwrap().starts_with("Couldn't answer: "));
        until("put back", || state(&b, "post_1") == Some(OPEN));
        c.refuse.store(false, Ordering::SeqCst);
        b.answer_ask("post_1", Some(1), None).unwrap();
        assert_eq!(b.answer_refused("post_1"), None, "cleared as the new answer starts");
        until("your reply, kept", || post(&b, "post_4").is_some());
        assert_eq!(state(&b, "post_1"), Some(ANSWERED));
        assert_eq!(b.answer_refused("post_1"), None, "and once core took it");
    }

    /// Your post edited: the new words at once, then GetPost and UpdatePost as Swift's `edit` (the other blocks as core
    /// has them), core's post in its place; someone else's post is refused before anything's sent.
    #[test]
    fn an_edit_shows_at_once_and_goes_to_core_with_every_block_as_swifts() {
        let (mut b, seen, c) = board();
        c.slow_ms.store(200, Ordering::SeqCst);
        assert!(b.is_mine(&post(&b, "post_3").unwrap()));
        assert!(!b.is_mine(&post(&b, "post_2").unwrap()));
        b.edit_post("post_3", "second try").unwrap();
        assert_eq!(rules::editable_text(&post(&b, "post_3").unwrap()), "second try", "at once");
        until("UpdatePost", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("PATCH", "/v1/workspaces/ws_1/posts/post_3"));
        assert_eq!(body["blocks"][0]["text"]["markdown"], json!("second try"));
        assert_eq!(body["blocks"][1]["chart"]["title"], json!("Tests"), "its chart kept: {body}");
        assert!(seen.lock().unwrap().iter().any(|(m, p, _)| m == "GET" && p == "/v1/workspaces/ws_1/posts/post_3"), "read first, as Swift");
        until("core's post", || post(&b, "post_3").is_some_and(|p| p.edited_at.is_set()));
        assert_eq!(rules::editable_text(&post(&b, "post_3").unwrap()), "second try");
        assert_eq!(b.edit_post("post_2", "mine now"), Err("You can only edit your own posts".into()));
        assert_eq!(writes(&seen).len(), 1, "nothing sent for velocity's");
        // turned down: the words as they were, saying why
        c.refuse.store(true, Ordering::SeqCst);
        b.edit_post("post_3", "third try").unwrap();
        until("put back", || rules::editable_text(&post(&b, "post_3").unwrap()) == "second try");
        let lines = b.take_refused();
        assert!(lines.len() == 1 && lines[0].starts_with("Couldn't save the edit: "), "{lines:?}");
    }

    /// Your post deleted: gone at once, DeletePost, then the thread read again; core turning it down puts it back where
    /// it was; someone else's is refused.
    #[test]
    fn a_delete_takes_your_post_away_at_once_and_one_turned_down_comes_back_where_it_was() {
        let (mut b, seen, c) = board();
        c.refuse.store(true, Ordering::SeqCst);
        b.delete_post("post_3").unwrap();
        assert!(post(&b, "post_3").is_none(), "at once");
        until("put back", || post(&b, "post_3").is_some());
        assert_eq!(b.posts("thr_9").iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["post_1", "post_2", "post_3"], "where it was");
        let lines = b.take_refused();
        assert!(lines.len() == 1 && lines[0].starts_with("Couldn't remove the post: "), "{lines:?}");
        c.refuse.store(false, Ordering::SeqCst);
        b.delete_post("post_3").unwrap();
        until("DeletePost", || writes(&seen).len() == 2);
        let (m, path, _) = writes(&seen)[1].clone();
        assert_eq!((m.as_str(), path.as_str()), ("DELETE", "/v1/workspaces/ws_1/posts/post_3"));
        until("core's delete", || c.deleted.load(Ordering::SeqCst));
        reload(&b);
        assert!(post(&b, "post_3").is_none(), "gone, read again");
        assert_eq!(b.delete_post("post_2"), Err("You can only delete your own posts".into()));
        assert_eq!(writes(&seen).len(), 2);
        assert!(b.take_refused().is_empty());
    }

    /// The "/" list is core's (ListCommands), not the fixture's: nothing before core's first answer, then kept, read
    /// again only once it's 30 s old.
    #[test]
    fn the_slash_list_is_cores_read_once_and_kept() {
        let (b, seen, c) = board();
        let names = |b: &LiveBoard| b.commands().into_iter().map(|c| c.name).collect::<Vec<_>>();
        until("core's list", || names(&b) == ["spawn", "pin"]);
        for _ in 0..5 {
            assert_eq!(names(&b), ["spawn", "pin"]);
            // time for a read asked for here to reach core, if one was
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(names(&b), ["spawn", "pin"]);
        assert_eq!(c.listed.load(Ordering::SeqCst), 1, "read once, then kept");
        assert!(seen.lock().unwrap().iter().any(|(m, p, _)| m == "GET" && p.starts_with("/v1/workspaces/ws_1/commands")));
        assert_ne!(names(&b), next_board::fixture_commands().into_iter().map(|c| c.name).collect::<Vec<_>>());
        // 30 s on: read again, the old list shown meanwhile
        b.shared.state.lock().unwrap().post_writes.commands.as_mut().unwrap().1 -= super::COMMANDS_STALE;
        assert_eq!(names(&b), ["spawn", "pin"], "the last list meanwhile");
        until("read again", || names(&b) == ["despawn", "pin"]);
        assert_eq!(c.listed.load(Ordering::SeqCst), 2);
    }

    /// A stand-in core with a session's question (post_5, asked in mac-m4's pane w1:p2), a permission (post_6, a
    /// rule for mac-m4) and a question naming its machine by id alone (post_7, in the Air's pane w2:p1) in thr_9, and
    /// the workspace's nodes, which name both machines; `refuse` turns their answers down.
    fn signed_core(refuse: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core_parallel(move |method, path, _| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]})),
                ("GET", "/v1/workspaces/ws_1/threads") => (200, json!({"threads": [{"id": "thr_9", "title": "Planning", "channel": {"id": "ch_2"}}]})),
                ("GET", r) if r.ends_with("/nodes") => (200, json!({"nodes": [
                    {"id": "node_3", "name": "m4", "online": true, "machine": {"id": "machine_1", "name": "mac-m4"}},
                    {"id": "node_7", "name": "air", "online": true, "machine": {"id": "machine_16530", "name": "jamess-macbook-air"}}]})),
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [
                    {"id": "post_7", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"ask": {"state": "STATE_OPEN",
                        "question": {"id": "q_6", "text": "Go on?", "options": [{"key": "y", "label": "Yes"}], "machine": {"id": "machine_16530"}, "pane": "w2:p1"}}}]},
                    {"id": "post_6", "thread": {"id": "thr_9"}, "author": {"id": "mem_370", "name": "patchbay"}, "blocks": [{"ask": {"state": "STATE_OPEN",
                        "permission": {"id": "perm_3", "rule": "Bash(cargo build:*)", "list": "permissions.allow", "machine": {"id": "machine_1", "name": "mac-m4"},
                                       "file": "~/.claude/settings.json", "why": "builds"}}}]},
                    {"id": "post_5", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"ask": {"state": "STATE_OPEN",
                        "question": {"id": "q_4", "text": "Run it?", "options": [{"key": "1", "label": "Yes"}, {"key": "esc", "label": "No"}],
                                     "machine": {"id": "machine_1", "name": "mac-m4"}, "pane": "w1:p2"}}}]}]})),
                ("POST", r) if r.contains("/questions/") || r.contains("/permissions/") => {
                    std::thread::sleep(Duration::from_millis(100));
                    if refuse.load(Ordering::SeqCst) {
                        return (409, json!({"error": {"code": "conflict", "message": "decided already"}}));
                    }
                    (200, json!({}))
                }
                _ => (200, json!({})),
            }
        })
    }

    /// The board on `signed_core`, with this Mac's device key in (Some) or none.
    fn signed_board(key: Option<next_device::DeviceKey>, writes: Writes) -> (LiveBoard, next_device::stand_in::Seen, Arc<AtomicBool>) {
        let refuse = Arc::new(AtomicBool::new(false));
        let (url, seen) = signed_core(refuse.clone());
        // VEL-105: the owner's check passes at once here (a test of its own cancels it)
        let b = LiveBoard::open(&url, "tok").with_writes(writes).with_owner_check(Arc::new(|_: &str| Ok(())));
        until("the first load", || b.loaded());
        b.threads("ch_2");
        until("the channel's threads", || b.threads("ch_2").len() == 1);
        b.posts("thr_9");
        until("the thread's posts", || b.posts("thr_9").len() == 3);
        until("the nodes", || b.nodes().len() >= 2);
        // in, as register_device leaves it once core says so (after the load, which reads this Mac's device)
        if let Some(k) = key {
            *b.shared.key.lock().unwrap() = Some(k);
            *b.shared.device.lock().unwrap() = Some(next_board::DeviceState::In);
        }
        (b, seen, refuse)
    }

    /// A stand-in device key, and its public half to check signatures with.
    fn device() -> (next_device::DeviceKey, Vec<u8>) {
        let signer = Arc::new(next_device::stand_in::StandIn::new());
        let public = signer.public_key_bytes();
        (next_device::DeviceKey::new(signer), public)
    }

    /// The signature a request carries, checked as the node checks it (over "pointman-sig-v1\n" + payload), and its
    /// payload as JSON.
    fn signed_payload(req: &Value, public: &[u8], fp: &str) -> Value {
        use base64::Engine;
        let s = &req["signed"];
        assert_eq!(s["device"].as_str(), Some(fp), "signed by this Mac's device");
        let payload = s["payload"].as_str().expect("a payload");
        let sig = base64::engine::general_purpose::STANDARD.decode(s["signature"].as_str().unwrap()).unwrap();
        assert!(next_device::stand_in::verify(public, format!("{}{payload}", next_device::DOMAIN).as_bytes(), &sig), "a good signature");
        serde_json::from_str(payload).unwrap()
    }

    /// VEL-83: a session's option answered from Next goes as Swift's QuestionCard sends it: AnswerQuestion with the
    /// option's key, signed by this Mac's device (session.answer, the question, its pane, key, workspace and machine);
    /// shown answered with the option's words at once. With no device key in, it goes unsigned, as Swift's.
    #[test]
    fn a_sessions_question_is_answered_with_its_key_signed_by_this_macs_device() {
        let (key, public) = device();
        let fp = key.fingerprint().unwrap();
        let (mut b, seen, _) = signed_board(Some(key), Writes::All);
        b.answer_ask("post_5", Some(2), None).unwrap();
        let shown = post(&b, "post_5").unwrap();
        let ask = rules::ask_of(&shown).unwrap();
        assert_eq!((ask.state.to_i32(), ask.answer.as_option().and_then(|a| a.text.clone())), (ANSWERED, Some("No".into())), "at once");
        until("AnswerQuestion", || !writes(&seen).is_empty());
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/questions/q_4:answer"));
        assert_eq!((req["question"]["id"].clone(), req["key"].clone()), (json!("q_4"), json!("esc")));
        let p = signed_payload(&req, &public, &fp);
        assert_eq!((p["op"].clone(), p["question"].clone(), p["pane"].clone(), p["key"].clone()), (json!("session.answer"), json!("q_4"), json!("w1:p2"), json!("esc")));
        assert_eq!((p["ws"].clone(), p["machine"].clone()), (json!("ws_1"), json!("mac-m4")));
        assert!(p["ts"].as_i64().is_some() && p["nonce"].as_str().is_some_and(|n| n.len() == 32));
        assert!(b.take_refused().is_empty());
        // its machine sent by id alone: signed for it by the name its node gives it (MachineNames.name)
        b.answer_ask("post_7", Some(1), None).unwrap();
        until("the second AnswerQuestion", || writes(&seen).len() == 2);
        let (_, path, req) = writes(&seen)[1].clone();
        assert_eq!(path, "/v1/workspaces/ws_1/questions/q_6:answer");
        let p = signed_payload(&req, &public, &fp);
        assert_eq!((p["machine"].clone(), p["pane"].clone(), p["key"].clone()), (json!("jamess-macbook-air"), json!("w2:p1"), json!("y")));
        // no device key in: unsigned
        let (mut b, seen, _) = signed_board(None, Writes::All);
        b.answer_ask("post_5", Some(1), None).unwrap();
        until("AnswerQuestion", || !writes(&seen).is_empty());
        let (_, _, req) = writes(&seen)[0].clone();
        assert_eq!(req["key"], json!("1"));
        assert!(req.get("signed").is_none(), "unsigned: {req}");
    }

    /// A permission's Approve goes as Swift's PermissionCard sends it: ApprovePermission signed by this Mac's device
    /// (permission.add with the card's request, rule, list and file, the workspace and its machine); Not now goes
    /// unsigned (DeclinePermission). Approve with no key in changes nothing and sends nothing; one core turns down goes
    /// back, saying why.
    #[test]
    fn a_permissions_approve_is_signed_and_not_now_is_not() {
        let (key, public) = device();
        let fp = key.fingerprint().unwrap();
        let (mut b, seen, refuse) = signed_board(Some(key), Writes::All);
        assert!(b.signs(), "a key that's in: the card offers Approve");
        b.decide_permission("post_6", true).unwrap();
        assert_eq!(state(&b, "post_6"), Some(ANSWERED), "approved at once");
        until("ApprovePermission", || !writes(&seen).is_empty());
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/permissions/perm_3:approve"));
        assert_eq!(req["permission"]["id"], json!("perm_3"));
        let p = signed_payload(&req, &public, &fp);
        assert_eq!(p, json!({"op": "permission.add", "request": "perm_3", "rule": "Bash(cargo build:*)", "list": "permissions.allow",
            "file": "~/.claude/settings.json", "ws": "ws_1", "machine": "mac-m4", "ts": p["ts"], "nonce": p["nonce"]}));
        assert!(b.decide_permission("post_6", false).is_err(), "decided already: nothing sent");
        // Not now, and turned down: back to open, saying why
        let (mut b, seen, refuse2) = signed_board(None, Writes::All);
        assert!(!b.signs(), "no key: the card says so in place of its buttons");
        assert_eq!(b.decide_permission("post_6", true), Err(rules::NO_KEY.into()), "no key: nothing changes");
        assert_eq!(state(&b, "post_6"), Some(OPEN));
        refuse2.store(true, Ordering::SeqCst);
        b.decide_permission("post_6", false).unwrap();
        assert_eq!(state(&b, "post_6"), Some(4), "declined at once");
        until("put back", || state(&b, "post_6") == Some(OPEN));
        let (m, path, req) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/permissions/perm_3:decline"));
        assert!(req.get("signed").is_none(), "unsigned");
        let lines = b.take_refused();
        assert!(lines.len() == 1 && lines[0].starts_with("Couldn't decline it: ") && lines[0].contains("decided already"), "{lines:?}");
        assert_eq!(writes(&seen).len(), 1, "the Approve with no key sent nothing");
        let _ = refuse;
    }

    /// VEL-105: a permission's Approve asks the owner first; cancelled, nothing is signed or sent, the card is open
    /// again and the line says so. Not now asks nothing.
    #[test]
    fn a_permissions_approve_asks_the_owner_and_a_cancel_sends_nothing() {
        let (key, _) = device();
        let (b, seen, _) = signed_board(Some(key), Writes::All);
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let a2 = asked.clone();
        let mut b = b.with_owner_check(Arc::new(move |why: &str| {
            a2.lock().unwrap().push(why.to_string());
            Err(next_device::owner::CANCELLED.to_string())
        }));
        b.decide_permission("post_6", true).unwrap();
        until("put back", || state(&b, "post_6") == Some(OPEN));
        assert_eq!(asked.lock().unwrap().clone(), vec!["let mac-m4 allow Bash(cargo build:*) in ~/.claude/settings.json".to_string()]);
        assert_eq!(b.take_refused(), vec![format!("{}: Cancelled.", rules::APPROVE_REFUSED)]);
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty(), "nothing sent");
        b.decide_permission("post_6", false).unwrap();
        until("DeclinePermission", || !writes(&seen).is_empty());
        assert_eq!(asked.lock().unwrap().len(), 1, "Not now asked nothing");
    }

    /// Held to the scratch thread, a question's answer and a permission's Approve or Not now are refused before
    /// anything changes: they act on a machine, not in a thread.
    #[test]
    fn a_scratch_only_board_answers_no_question_and_decides_no_permission() {
        let (key, _) = device();
        let (mut b, seen, _) = signed_board(Some(key), Writes::Thread("thr_9".into()));
        assert!(b.answer_ask("post_5", Some(1), None).unwrap_err().contains("Next writes only in thr_9"));
        assert!(b.decide_permission("post_6", true).unwrap_err().contains("Next writes only in thr_9"));
        assert!(b.decide_permission("post_6", false).is_err());
        assert_eq!((state(&b, "post_5"), state(&b, "post_6")), (Some(OPEN), Some(OPEN)), "nothing changed");
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty(), "nothing sent");
    }

    /// Held to the scratch thread (VEL-44), a decision, an edit and a delete in another thread are refused before
    /// anything changes or is sent, with the line saying so; in the scratch thread they go.
    #[test]
    fn a_scratch_only_board_answers_edits_and_deletes_only_in_its_thread() {
        let (mut b, seen, _) = board_with(Writes::Thread("thr_43983".into()));
        let why = b.answer_ask("post_1", Some(1), None).unwrap_err();
        assert!(why.contains("thr_43983"), "{why}");
        assert_eq!(state(&b, "post_1"), Some(OPEN), "nothing changed");
        assert!(b.edit_post("post_3", "x").is_err());
        assert!(b.delete_post("post_3").is_err());
        assert_eq!(rules::editable_text(&post(&b, "post_3").unwrap()), "first try");
        std::thread::sleep(Duration::from_millis(200));
        assert!(writes(&seen).is_empty(), "nothing sent");
        // the client's own lock holds without the board's: core never hears it
        let (mut b, seen, _) = board_with(Writes::All);
        b = b.with_client_lock_only(Writes::Thread("thr_43983".into()));
        b.answer_ask("post_1", Some(1), None).unwrap();
        until("put back", || state(&b, "post_1") == Some(OPEN));
        assert!(writes(&seen).is_empty(), "withheld by the client");
        let lines = b.take_refused();
        assert!(lines.iter().any(|l| l.starts_with("Couldn't answer: ") && l.contains("thr_43983")), "said: {lines:?}");
    }
}
