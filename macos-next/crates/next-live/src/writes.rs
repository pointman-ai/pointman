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

use next_board::{Pin, pb};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::{Shared, State, call};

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
pub(crate) type Writer = std::sync::Mutex<Option<Sender<Work>>>;

pub(crate) fn send(shared: &Arc<Shared>, client: &Client, job: Job) {
    send_work(shared, client, Work::Call(job));
}

pub(crate) fn send_work(shared: &Arc<Shared>, client: &Client, work: Work) {
    let mut w = shared.writer.lock().unwrap();
    let tx = w.get_or_insert_with(|| {
        let (tx, rx) = channel::<Work>();
        let (s, c) = (shared.clone(), client.clone());
        std::thread::Builder::new()
            .name("live-writer".into())
            .spawn(move || {
                while let Ok(work) = rx.recv() {
                    let (done, back, took): (Result<Value, String>, Back, Took) = match work {
                        Work::Call(job) => {
                            let ask = match job.late {
                                Some(late) => late(&s.state.lock().unwrap()),
                                None => Some((job.method, job.req)),
                            };
                            let Some((method, req)) = ask else { continue };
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
                    s.changed();
                }
            })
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
    let (channel, title) = st
        .threads
        .iter()
        .find_map(|(c, ts)| ts.iter().find(|t| t.id == thread).map(|t| (c.clone(), t.title.clone())))
        .or_else(|| st.extra.get(&thread).map(|t| (t.channel.as_option().map(|c| c.id.clone()).unwrap_or_default(), t.title.clone())))
        .unwrap_or_default();
    let ch_name = st.channels.iter().find(|c| c.id == channel).map(|c| {
        if next_board::is_dm(c) { "a DM".to_string() } else { format!("#{}", c.name.as_deref().unwrap_or_default()) }
    });
    let ch = ch_name.as_deref().map(|n| (channel.as_str(), n));
    Some(next_board::writes::provisional(&p, &thread, &title, ch, None, side, next_board::unix_now()))
}

fn set_pin(st: &mut State, post: &str, pin: Option<Pin>) {
    let list = st.pins.get_or_insert_with(Vec::new);
    list.retain(|p| p.post != post);
    if let Some(p) = pin {
        list.insert(0, p);
    }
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
        req: json!({"post": post_ref(post), "side": side}),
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
    shared.state.lock().unwrap().follows = Some(roots);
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
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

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
        next_device::stand_in::core(move |method, path, _body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let linked = json!({"members": [{"id": "mem_5", "handle": "velocity", "name": "Velocity"}],
                "channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}],
                "threads": [{"id": "thr_9", "title": "Planning", "channel": {"id": "ch_2"}}]});
            let pin = |post: &str, side: bool| json!({"post": {"id": post}, "thread": {"id": "thr_9"}, "channel": {"id": "ch_2"},
                "side": side, "pinnedAt": "2026-11-07T00:00:00Z", "author": {"id": "mem_5"}, "excerpt": "core's words"});
            let refused = || (422, json!({"error": {"code": "invalid_request", "message": "not today"}}));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]})),
                ("GET", "/v1/workspaces/ws_1/threads") => {
                    (200, json!({"threads": [{"id": "thr_9", "title": "Planning", "channel": {"id": "ch_2"}}]}))
                }
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [
                    {"id": "post_1", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "first\nwords"}}]},
                    {"id": "post_2", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "second"}}]}]})),
                ("GET", "/v1/workspaces/ws_1/pins") => (200, json!({"postPins": [pin("post_2", false)], "linked": linked})),
                ("GET", "/v1/workspaces/ws_1/follows") => (200, json!({"follows": [{"post": {"id": "post_2"}, "thread": {"id": "thr_9"}}]})),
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

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    use std::sync::Arc;

    fn board() -> (LiveBoard, next_device::stand_in::Seen, Arc<AtomicBool>) {
        let refuse = Arc::new(AtomicBool::new(false));
        let (url, seen) = core(refuse.clone());
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        b.threads("ch_2");
        until("the channel's threads", || b.threads("ch_2").len() == 1);
        b.posts("thr_9");
        until("the thread's posts", || b.posts("thr_9").len() == 2);
        (b, seen, refuse)
    }

    #[test]
    fn a_pin_shows_at_once_then_goes_to_core_with_swifts_fields_and_its_row_is_cores_after() {
        let (mut b, seen, _) = board();
        assert_eq!(b.pinned("post_2"), Some(false), "core's pin, loaded with everything");
        b.pin_post("post_1", false).unwrap();
        assert_eq!(b.pinned("post_1"), Some(false), "at once");
        let row = b.pins().unwrap()[0].clone();
        assert_eq!((row.post.as_str(), row.excerpt.as_str(), row.place()), ("post_1", "first words", "Planning · #pm-velocity".into()));
        until("PinPost", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/posts/post_1:pin"));
        assert_eq!(body["side"], json!(false));
        until("core's row", || b.pins().unwrap()[0].excerpt == "core's words");
        assert_eq!(b.pins().unwrap()[0].author_name, "Velocity", "named from core's linked");
        // the side thread's pin, then unpinned: in that order on core
        b.pin_post("post_1", true).unwrap();
        b.unpin_post("post_1").unwrap();
        assert_eq!(b.pinned("post_1"), None);
        until("both", || writes(&seen).len() == 3);
        let w = writes(&seen);
        assert_eq!((w[1].1.as_str(), w[1].2["side"].clone()), ("/v1/workspaces/ws_1/posts/post_1:pin", json!(true)));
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
