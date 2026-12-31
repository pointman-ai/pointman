//! Board writes on core (VEL-46), as the Swift app sends them: PinPost {post, side} and UnpinPost {post}
//! (BoardV1+Board.swift's `pin`, `unpin`), CreateFollow {post} and DeleteFollow {post} (`follow`), and ControlPane
//! {pane} with no grant for the banner's Stop (PaneControl.swift's `stopControl`). Each shows here at once, then goes
//! to core on the writer, one after another in the order they were made (Swift chains a post's calls the same way): a
//! pin then its Undo reach core in that order. One core turns down is put back as it was, unless it's been changed
//! again since, and its line ("Couldn't pin it: …", core's words) waits for the app (`take_refused`). An unpin core
//! says wasn't pinned (its 404) is unpinned all the same.
//!
//! Your follows (ListFollows) load with everything and are kept by `follow.updated`.

use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use next_board::{Pin, pb, reactions};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::{Shared, State, call, keep};

/// Puts a write back as it was, if it's still as the write made it, given core's refusal; the line to show (None: not
/// a failure after all).
pub(crate) type Back = Box<dyn FnOnce(&mut State, &str) -> Option<String> + Send>;
/// What core's answer brings, when it takes the write.
pub(crate) type Took = Box<dyn FnOnce(&mut State, Value) + Send>;

/// A call made as it's sent, from the cache as it is then (the move core answered an earlier write with, the revision
/// its answer brought): its method and body; None, nothing to send after all.
pub(crate) type Late = Box<dyn FnOnce(&State) -> Option<(&'static str, Value)> + Send>;

/// One write on its way to core: the call, and what to do with core's answer.
pub(crate) struct Job {
    pub(crate) method: &'static str,
    pub(crate) req: Value,
    /// set: the call is made from this as it's sent, in place of `method` and `req`
    pub(crate) late: Option<Late>,
    pub(crate) back: Back,
    pub(crate) took: Took,
}

/// A write of more than one call (a call per layer, read again and sent again: config_writes.rs), made on the writer in
/// its turn, the state's lock not held: core's last answer, or the refusal to put it back by.
pub(crate) type Run = Box<dyn FnOnce(&Shared, &Client) -> Result<Value, String> + Send>;

/// What the writer takes, in order: one call, or a write of its own calls.
pub(crate) enum Work {
    Call(Job),
    Run { run: Run, back: Back, took: Took },
}

/// The writer: one thread, made with the first write, taking them in order.
pub(crate) type Writer = crate::locks::Mutex<Option<Sender<Work>>>;

pub(crate) fn send(shared: &Arc<Shared>, client: &Client, job: Job) {
    send_work(shared, client, Work::Call(job));
}

pub(crate) fn send_work(shared: &Arc<Shared>, client: &Client, work: Work) {
    let mut w = shared.writer.lock().unwrap();
    let tx = w.get_or_insert_with(|| {
        let (tx, rx) = channel::<Work>();
        let (s, c) = (shared.clone(), client.clone());
        let mut busy = false;
        std::thread::Builder::new()
            .name("live-writer".into())
            .spawn(move || keep::kept(&s, "live-writer", || {
                // a panic (keep.rs) took the write it was on: say so, and let its pane be asked for again
                if std::mem::replace(&mut busy, false) {
                    let mut st = s.state.lock().unwrap();
                    st.layout.asking.clear();
                    st.refused.push("Something went wrong here, so your last change may not be saved.".into());
                    drop(st);
                    s.changed();
                }
                while let Ok(work) = rx.recv() {
                    busy = true;
                    let (done, back, took): (Result<Value, String>, Back, Took) = match work {
                        Work::Call(job) => {
                            let ask = match job.late {
                                Some(late) => late(&s.state.lock().unwrap()),
                                None => Some((job.method, job.req)),
                            };
                            let Some((method, req)) = ask else {
                                busy = false;
                                continue;
                            };
                            (call(&c, method, req), job.back, job.took)
                        }
                        Work::Run { run, back, took } => (run(&s, &c), back, took),
                    };
                    let mut st = s.state.lock().unwrap();
                    match done {
                        Ok(v) => took(&mut st, v),
                        Err(e) => {
                            if let Some(line) = back(&mut st, &e) {
                                st.refused.push(line);
                            }
                        }
                    }
                    drop(st);
                    busy = false;
                    s.changed();
                }
            }))
            .unwrap();
        tx
    });
    let _ = tx.send(work);
}

/// Core's words in a refusal (the client's error, less its status and code where it gives them).
pub(crate) fn words(e: &str) -> String {
    let w = e.rsplit_once(": ").map(|(_, w)| w).unwrap_or(e).trim();
    // "core: 422 not today": the words, not the status
    match w.split_once(' ') {
        Some((n, rest)) if n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()) => rest.trim().to_string(),
        _ => w.to_string(),
    }
}

/// A 404 of core's own (not a missing route): the thing isn't there.
pub(crate) fn not_found(e: &str) -> bool {
    e.contains("not_found") || e.contains("404")
}

fn post_ref(id: &str) -> Value {
    json!({"id": id})
}

/// The pin a post makes, as it shows before core's answer: named as the cached thread and channel name it.
fn provisional(st: &State, post: &str, side: bool) -> Option<Pin> {
    let found = st.posts.iter().find_map(|(t, ps)| ps.iter().find(|p| p.id == post).map(|p| (t.clone(), p.clone()))).or_else(|| {
        st.sides.values().find_map(|s| s.posts.iter().find(|p| p.id == post).map(|p| (s.thread.clone(), p.clone())))
    });
    let (thread, p) = found?;
    let title = crate::find(st, &thread).map(|c| if next_board::is_dm(c) { "a DM".to_string() } else { next_board::title(c) }).unwrap_or_default();
    Some(next_board::writes::provisional(&p, &thread, &title, None, None, side, next_board::unix_now()))
}

fn set_pin(st: &mut State, post: &str, pin: Option<Pin>) {
    let list = st.pins.get_or_insert_with(Vec::new);
    list.retain(|p| p.post != post);
    if let Some(p) = pin {
        list.insert(0, p);
    }
}

/// You, as a reaction names its people.
fn me_ref(st: &State) -> pb::MemberRef {
    pb::MemberRef { id: st.me_id.clone(), name: st.me.clone(), ..Default::default() }
}

/// Each activity list here that holds `post`: its thread's main stream, the side threads it's in.
fn each_activity(st: &mut State, post: &str, mut f: impl FnMut(&mut Vec<pb::PostActivity>)) {
    let st = &mut *st;
    for (thread, posts) in st.posts.iter() {
        if posts.iter().any(|p| p.id == post) {
            f(st.activity.entry(thread.clone()).or_default());
        }
    }
    for side in st.sides.values_mut().filter(|s| s.posts.iter().any(|p| p.id == post)) {
        f(&mut side.activity);
    }
}

/// Your reaction on a post, on if it wasn't yours, off if it was (next_board::reactions, Swift's `react`): in its
/// activity at once, wherever it's shown, then CreateReaction or DeleteReaction {post, emoji} on the writer. Core's
/// answer to an add is the emoji as core has it, everyone on it. One core turns down goes back, unless changed since:
/// "Couldn't react: …", in core's words. Ok: whether yours is on now.
pub(crate) fn react(shared: &Arc<Shared>, client: &Client, post: &str, emoji: &str) -> Result<bool, String> {
    let on = {
        let mut st = shared.state.lock().unwrap();
        let me = me_ref(&st);
        let mut was = None;
        each_activity(&mut st, post, |a| {
            was.get_or_insert(reactions::mine(a, post, emoji, &me));
        });
        let Some(was) = was else { return Err("That post isn't loaded here".into()) };
        each_activity(&mut st, post, |a| {
            reactions::set(a, post, emoji, &me, !was);
        });
        !was
    };
    shared.changed();
    let (method, req) = reactions::request(post, emoji, on);
    let (p1, p2, e1, e2) = (post.to_string(), post.to_string(), emoji.to_string(), emoji.to_string());
    send(shared, client, Job {
        method,
        req,
        late: None,
        back: Box::new(move |st, e| {
            let me = me_ref(st);
            let mut put = false;
            each_activity(st, &p1, |a| put |= reactions::set(a, &p1, &e1, &me, !on));
            put.then(|| format!("{}: {}", reactions::REFUSED, words(e)))
        }),
        took: Box::new(move |st, v| {
            let Ok(r) = serde_json::from_value::<pb::CreateReactionResponse>(v) else { return };
            let Some(reaction) = r.reaction.into_option() else { return };
            let me = me_ref(st);
            // still yours as the write made it: core's people on it, in place of ours
            each_activity(st, &p2, |a| {
                if reactions::mine(a, &p2, &e2, &me) == on {
                    reactions::took(a, &p2, reaction.clone());
                }
            });
        }),
    });
    Ok(on)
}

fn pinned(st: &State, post: &str) -> Option<bool> {
    st.pins.as_ref()?.iter().find(|p| p.post == post).map(|p| p.side)
}

pub(crate) fn pin(shared: &Arc<Shared>, client: &Client, post: &str, side: bool) -> Result<(), String> {
    let was = {
        let mut st = shared.state.lock().unwrap();
        let was = st.pins.as_ref().and_then(|l| l.iter().find(|p| p.post == post).cloned());
        if was.as_ref().is_some_and(|p| p.side == side) {
            return Ok(());
        }
        let row = match &was {
            Some(p) => Some(Pin { side, ..p.clone() }),
            None => provisional(&st, post, side),
        };
        let Some(row) = row else { return Err("That post isn't loaded here".into()) };
        set_pin(&mut st, post, Some(row));
        was
    };
    shared.changed();
    let (p1, p2) = (post.to_string(), post.to_string());
    send(shared, client, Job {
        method: "PinPost",
        req: json!({"post": post_ref(post), "withThread": side}),
        late: None,
        back: Box::new(move |st, e| {
            (pinned(st, &p1) == Some(side)).then(|| {
                set_pin(st, &p1, was);
                format!("Couldn't pin it: {}", words(e))
            })
        }),
        // core's pin, named from its linked: the row is core's now (unless it's been changed since)
        took: Box::new(move |st, v| {
            let Ok(r) = serde_json::from_value::<pb::PinPostResponse>(v) else { return };
            let Some(pin) = r.pin.as_option().and_then(|p| Pin::from_core(p, &r.linked)) else { return };
            if pinned(st, &p2) == Some(side) {
                set_pin(st, &p2, Some(pin));
            }
        }),
    });
    Ok(())
}

pub(crate) fn unpin(shared: &Arc<Shared>, client: &Client, post: &str) -> Result<(), String> {
    let was = {
        let mut st = shared.state.lock().unwrap();
        let was = st.pins.as_ref().and_then(|l| l.iter().find(|p| p.post == post).cloned());
        set_pin(&mut st, post, None);
        was
    };
    shared.changed();
    let p1 = post.to_string();
    send(shared, client, Job {
        method: "UnpinPost",
        req: json!({"post": post_ref(post)}),
        late: None,
        back: Box::new(move |st, e| {
            // not pinned on core: unpinned all the same
            if not_found(e) || pinned(st, &p1).is_some() {
                return None;
            }
            set_pin(st, &p1, was);
            Some(format!("Couldn't unpin it: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

fn set_follow(st: &mut State, root: &str, on: bool) {
    let list = st.follows.get_or_insert_with(Vec::new);
    list.retain(|r| r != root);
    if on {
        list.push(root.to_string());
    } else if let Some(shown) = &mut st.followed {
        shown.retain(|f| f.root != root);
    }
}

pub(crate) fn follow(shared: &Arc<Shared>, client: &Client, root: &str, on: bool) -> Result<(), String> {
    let was = {
        let mut st = shared.state.lock().unwrap();
        let was = st.follows.as_ref().is_some_and(|l| l.iter().any(|r| r == root));
        if was == on {
            return Ok(());
        }
        set_follow(&mut st, root, on);
        was
    };
    shared.changed();
    let r1 = root.to_string();
    send(shared, client, Job {
        method: if on { "CreateFollow" } else { "DeleteFollow" },
        req: json!({"post": post_ref(root)}),
        late: None,
        back: Box::new(move |st, e| {
            let now = st.follows.as_ref().is_some_and(|l| l.iter().any(|r| r == &r1));
            (now == on).then(|| {
                set_follow(st, &r1, was);
                format!("Couldn't {}: {}", if on { "follow" } else { "unfollow" }, words(e))
            })
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

pub(crate) fn stop(shared: &Arc<Shared>, client: &Client, pane: &str) -> Result<(), String> {
    let grant = {
        let mut st = shared.state.lock().unwrap();
        let Some(g) = st.controlled.grant(pane) else { return Ok(()) };
        st.controlled.end(pane);
        g
    };
    shared.changed();
    send(shared, client, Job {
        method: "ControlPane",
        req: json!({"pane": {"id": pane}}),
        late: None,
        back: Box::new(move |st, e| {
            st.controlled.put(grant);
            Some(format!("Couldn't stop it: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// Your follows (ListFollows): the roots whose side threads you follow.
pub(crate) fn follows_of(shared: &Shared, client: &Client) -> Result<(), String> {
    let got: pb::ListFollowsResponse = call(client, "ListFollows", json!({}))?;
    let roots: Vec<String> = got.follows.iter().filter_map(|f| f.post.as_option().map(|p| p.id.clone())).filter(|id| !id.is_empty()).collect();
    let list = next_board::followed::of(&got);
    let mut st = shared.state.lock().unwrap();
    st.follows = Some(roots);
    st.followed = Some(list);
    drop(st);
    shared.changed();
    Ok(())
}

/// `follow.updated`: followed now, or not (no follow), once the list is known.
pub(crate) fn follow_updated(shared: &Shared, f: &pb::event::FollowUpdated) {
    let root = f.root.as_option().map(|r| r.id.clone()).or_else(|| f.follow.as_option().and_then(|x| x.post.as_option()).map(|p| p.id.clone()));
    let Some(root) = root.filter(|r| !r.is_empty()) else { return };
    let mut st = shared.state.lock().unwrap();
    if st.follows.is_some() {
        set_follow(&mut st, &root, f.follow.is_set());
        drop(st);
        shared.changed();
        // and its row in Threads, as core has it now
        shared.want(crate::Want::Follows);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    /// EXT-278: one write's panic ended the writer, and every write after it was lost without a word.
    #[test]
    fn a_write_that_panics_says_so_and_the_next_still_goes() {
        let (mut b, seen, _) = board();
        super::send(&b.shared, &b.client, super::Job {
            method: "UnpinPost",
            req: json!({"post": {"id": "post_1"}}),
            late: Some(Box::new(|_| panic!("a write's own panic"))),
            back: Box::new(|_, _| None),
            took: Box::new(|_, _| {}),
        });
        b.pin_post("post_1", false).unwrap();
        until("the pin after it", || !writes(&seen).is_empty());
        assert_eq!(b.take_refused(), ["Something went wrong here, so your last change may not be saved."]);
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// A stand-in core with a thread of two posts, one pin and one follow; `refuse` turns writes down, and
    /// `slow` holds each write's answer a moment (to see it shown before core's answer).
    fn core(refuse: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let linked = json!({"members": [{"id": "mem_5", "handle": "velocity", "name": "Velocity"}],
                "channels": [{"id": "ch_9", "kind": "KIND_CHANNEL", "name": "Planning"}]});
            let pin = |post: &str, side: bool| json!({"post": {"id": post}, "channel": {"id": "ch_9"},
                "withThread": side, "pinnedAt": "2026-11-07T00:00:00Z", "author": {"id": "mem_5"}, "excerpt": "core's words"});
            let refused = || (422, json!({"error": {"code": "invalid_request", "message": "not today"}}));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    (200, json!({"channels": [{"id": "ch_9", "kind": "KIND_CHANNEL", "name": "Planning"}]}))
                }
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [
                    {"id": "post_1", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "first\nwords"}}]},
                    {"id": "post_2", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "second"}}]}]})),
                ("GET", "/v1/workspaces/ws_1/pins") => (200, json!({"postPins": [pin("post_2", false)], "linked": linked})),
                ("GET", "/v1/workspaces/ws_1/follows") => (200, json!({"follows": [{"post": {"id": "post_2"}, "channel": {"id": "ch_9"}}]})),
                ("GET", r) if r.starts_with("/v1/workspaces/ws_1/posts/post_") && !r.contains("/reactions") => {
                    let post = r.rsplit('/').next().unwrap_or_default();
                    (200, json!({"post": {"id": post, "channel": {"id": "ch_9"}}}))
                }
                (_, r) if r.contains("/reactions") => {
                    // turned down or not as it comes in (a write still on its way isn't caught by a later refuse)
                    let no = refuse.load(Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(150));
                    if no {
                        return refused();
                    }
                    if method == "POST" {
                        // core's answer: the emoji with everyone on it, someone else's first
                        let emoji = body["emoji"].as_str().unwrap_or_default();
                        return (200, json!({"reaction": {"emoji": emoji, "by": [{"id": "mem_5", "name": "velocity"}, {"id": "mem_1", "name": "james"}]}}));
                    }
                    (200, json!({}))
                }
                (_, r) if r.ends_with(":pin") || r.ends_with(":unpin") || r.ends_with("/follows") || r.contains("/follows/") || r.ends_with(":control") => {
                    std::thread::sleep(Duration::from_millis(150));
                    if refuse.load(Ordering::SeqCst) {
                        return refused();
                    }
                    if r.ends_with(":pin") {
                        let post = r.trim_end_matches(":pin").rsplit('/').next().unwrap_or_default().to_string();
                        return (200, json!({"pin": pin(&post, false), "linked": linked}));
                    }
                    (200, json!({}))
                }
                _ => (200, json!({})),
            }
        })
    }

    /// a post's reactions as the board shows them: each emoji and who's on it
    fn reactions_of(b: &LiveBoard, post: &str) -> Vec<(String, Vec<String>)> {
        b.activity("ch_9")
            .into_iter()
            .filter(|a| a.post.as_option().is_some_and(|p| p.id == post))
            .flat_map(|a| a.reactions)
            .map(|r| (r.emoji, r.by.into_iter().map(|m| m.name).collect()))
            .collect()
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    use std::sync::Arc;

    fn board() -> (LiveBoard, next_device::stand_in::Seen, Arc<AtomicBool>) {
        let refuse = Arc::new(AtomicBool::new(false));
        let (url, seen) = core(refuse.clone());
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("your channels", || b.channels().len() == 1);
        b.posts("ch_9");
        until("the thread's posts", || b.posts("ch_9").len() == 2);
        (b, seen, refuse)
    }

    #[test]
    fn a_pin_shows_at_once_then_goes_to_core_with_swifts_fields_and_its_row_is_cores_after() {
        let (mut b, seen, _) = board();
        assert_eq!(b.pinned("post_2"), Some(false), "core's pin, loaded with everything");
        b.pin_post("post_1", false).unwrap();
        assert_eq!(b.pinned("post_1"), Some(false), "at once");
        let row = b.pins().unwrap()[0].clone();
        assert_eq!((row.post.as_str(), row.excerpt.as_str(), row.place()), ("post_1", "first words", "Planning".into()));
        until("PinPost", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/posts/post_1:pin"));
        assert_eq!(body["withThread"], json!(false));
        until("core's row", || b.pins().unwrap()[0].excerpt == "core's words");
        assert_eq!(b.pins().unwrap()[0].author_name, "Velocity", "named from core's linked");
        // the side thread's pin, then unpinned: in that order on core
        b.pin_post("post_1", true).unwrap();
        b.unpin_post("post_1").unwrap();
        assert_eq!(b.pinned("post_1"), None);
        until("both", || writes(&seen).len() == 3);
        let w = writes(&seen);
        assert_eq!((w[1].1.as_str(), w[1].2["withThread"].clone()), ("/v1/workspaces/ws_1/posts/post_1:pin", json!(true)));
        assert_eq!(w[2].1, "/v1/workspaces/ws_1/posts/post_1:unpin");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn writes_core_turns_down_go_back_and_say_why_in_cores_words() {
        let (mut b, seen, refuse) = board();
        refuse.store(true, Ordering::SeqCst);
        b.pin_post("post_1", false).unwrap();
        assert_eq!(b.pinned("post_1"), Some(false), "shown at once");
        b.follow("post_2", false).unwrap();
        assert_eq!(b.following("post_2"), Some(false), "at once");
        until("both answers", || writes(&seen).len() == 2 && b.pinned("post_1").is_none() && b.following("post_2") == Some(true));
        let lines = b.take_refused();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("Couldn't pin it: ") && lines[0].contains("not today"), "{lines:?}");
        assert!(lines[1].starts_with("Couldn't unfollow: "), "{lines:?}");
        let w = writes(&seen);
        assert_eq!((w[1].0.as_str(), w[1].1.as_str()), ("DELETE", "/v1/workspaces/ws_1/follows/post_2"));
        assert!(b.take_refused().is_empty(), "said once");
    }

    /// VEL-74: a reaction shows at once, then goes to core as Swift sends it (CreateReaction on the post's reactions,
    /// DeleteReaction with its emoji in the path); core's answer names everyone on it; one core turns down goes back,
    /// saying why in core's words. Next once dropped the tap: nothing reached core and nothing was said.
    #[test]
    fn a_reaction_shows_at_once_goes_to_core_as_swifts_and_one_turned_down_goes_back_saying_why() {
        let (mut b, seen, refuse) = board();
        let on = |b: &LiveBoard| reactions_of(b, "post_1");
        let named = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(b.react("post_1", "👍"), Ok(true));
        assert_eq!(on(&b), [("👍".to_string(), named(&["james"]))], "at once");
        until("CreateReaction", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/posts/post_1/reactions"));
        assert_eq!((body["post"]["id"].clone(), body["emoji"].clone()), (json!("post_1"), json!("👍")));
        until("core's people on it", || on(&b) == [("👍".to_string(), named(&["velocity", "james"]))]);
        // a second tap takes yours off; core hears it with the emoji in its path
        assert_eq!(b.react("post_1", "👍"), Ok(false));
        assert_eq!(on(&b), [("👍".to_string(), named(&["velocity"]))], "off at once, velocity's kept");
        until("DeleteReaction", || writes(&seen).len() == 2);
        let (m, path, _) = writes(&seen)[1].clone();
        assert_eq!((m.as_str(), path.as_str()), ("DELETE", "/v1/workspaces/ws_1/posts/post_1/reactions/%F0%9F%91%8D"));
        assert!(b.take_refused().is_empty());
        // turned down: shown, then put back, saying why
        refuse.store(true, Ordering::SeqCst);
        assert_eq!(b.react("post_2", "✅"), Ok(true));
        assert_eq!(reactions_of(&b, "post_2").len(), 1, "shown before core's answer");
        until("put back", || reactions_of(&b, "post_2").is_empty());
        assert_eq!(b.take_refused(), ["Couldn't react: not today"]);
        assert_eq!(b.react("post_nowhere", "✅"), Err("That post isn't loaded here".into()));
    }

    /// VEL-74 on James's board: Next writes only in the scratch thread there. A reaction on a post in it goes out (the
    /// guard asks core the post's thread first, GetPost); one on a post elsewhere is refused before anything changes,
    /// saying so.
    #[test]
    fn in_a_scratch_thread_board_a_reaction_there_goes_out_and_one_elsewhere_is_refused_saying_so() {
        let (b, seen, _) = board();
        let mut b = b.with_writes(pointman_client::Writes::Thread("ch_9".into()));
        assert_eq!(b.react("post_1", "👀"), Ok(true));
        until("CreateReaction", || !writes(&seen).is_empty());
        let asked: Vec<String> = seen.lock().unwrap().iter().map(|(m, p, _)| format!("{m} {p}")).collect();
        assert!(asked.iter().any(|a| a == "GET /v1/workspaces/ws_1/posts/post_1"), "the guard asked its thread: {asked:?}");
        assert_eq!(writes(&seen)[0].1, "/v1/workspaces/ws_1/posts/post_1/reactions");
        until("core's answer", || reactions_of(&b, "post_1").first().is_some_and(|(_, by)| by.len() == 2));
        assert!(b.take_refused().is_empty(), "nothing said");
        let mut elsewhere = b.with_writes(pointman_client::Writes::Thread("ch_43983".into()));
        let before = reactions_of(&elsewhere, "post_2");
        let said = elsewhere.react("post_2", "👀").unwrap_err();
        assert!(said.starts_with("Not sent: "), "{said}");
        assert_eq!(reactions_of(&elsewhere, "post_2"), before, "nothing changed");
    }

    #[test]
    fn follows_load_with_everything_and_follow_updated_keeps_them() {
        let (mut b, seen, _) = board();
        assert_eq!((b.following("post_2"), b.following("post_1")), (Some(true), Some(false)));
        b.follow("post_1", true).unwrap();
        until("CreateFollow", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str(), body["post"]["id"].clone()), ("POST", "/v1/workspaces/ws_1/follows", json!("post_1")));
        // unfollowed on another device
        let e = serde_json::from_value::<next_board::pb::Event>(json!({"followUpdated": {"root": {"id": "post_2"}}})).unwrap();
        crate::apply(&b.shared, e);
        assert_eq!(b.following("post_2"), Some(false));
    }

    #[test]
    fn stop_ends_the_grant_at_once_with_controlpane_and_no_grant() {
        let (mut b, seen, refuse) = board();
        let now = next_board::unix_now();
        let grant = next_board::controlled::fixture_grant("mac-m4", "pane_7", now + 600);
        b.shared.state.lock().unwrap().controlled.take(&grant, now);
        b.stop_control("pane_7").unwrap();
        assert!(b.controlled().here(Some("mac-m4"), None, now).is_empty(), "the banner goes at once");
        until("ControlPane", || !writes(&seen).is_empty());
        let (_, path, body) = writes(&seen)[0].clone();
        assert!(path.ends_with("/panes/pane_7:control"), "{path}");
        assert!(body.get("signed").is_none(), "no grant: stop ({body})");
        // turned down: it still holds
        b.shared.state.lock().unwrap().controlled.take(&grant, now);
        refuse.store(true, Ordering::SeqCst);
        b.stop_control("pane_7").unwrap();
        until("put back", || !b.controlled().here(Some("mac-m4"), None, now).is_empty());
        assert!(b.take_refused()[0].starts_with("Couldn't stop it: "));
    }
}
