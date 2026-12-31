//! Side threads: a post's side thread as ListPosts with `in_thread` gives it (the post first, then its replies, oldest
//! first), loaded the first time it's asked for, as the Swift app's `API.sideThread` loads it. A post that comes in with
//! `in_thread` (core's post.created, or one sent from here) joins its side thread, and the main stream only when it's
//! `also_in_channel`, as core's ListPosts has it; its root's line in `activity` goes up at once, as core's does, and
//! core's side.updated then says it as core has it (the Swift app's `sides[root]`).

use std::sync::Arc;

use next_board::{Post, PostActivity, pb};
use pointman_client::Client;
use serde_json::json;

use crate::{Shared, State, Want, call, ws};

/// A side thread as it loaded: its thread, its posts and what's around them (ListPosts' activity).
#[derive(Default)]
pub(crate) struct Side {
    pub thread: String,
    pub posts: Arc<Vec<Post>>,
    pub activity: Vec<PostActivity>,
}

/// A thread's posts, oldest first, every page (a thread of a thousand posts is five calls), and what's around them;
/// with `in_thread`, that post's side thread in place of the main stream.
pub(crate) fn list(shared: &Shared, client: &Client, thread: &str, in_thread: Option<&str>) -> Result<(Vec<Post>, Vec<PostActivity>), String> {
    let (mut posts, mut activity) = (vec![], vec![]);
    let mut after: Option<String> = None;
    for _ in 0..50 {
        let mut page = json!({"limit": 200});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        // a channel's own posts, or a post's thread: one or the other, as core takes it
        let mut req = json!({"order": "ORDER_OLDEST", "page": page});
        match in_thread {
            Some(root) => req["inThread"] = ws(root),
            None => req["channel"] = ws(thread),
        }
        let got: pb::ListPostsResponse = call(client, "ListPosts", req)?;
        crate::keep_linked(shared, got.linked.as_option());
        posts.extend(got.posts);
        activity.extend(got.activity);
        match got.page.next.clone() {
            Some(n) if !n.is_empty() => after = Some(n),
            _ => break,
        }
    }
    Ok((posts, activity))
}

/// Loads `root`'s side thread in `thread` (Want::Side).
pub(crate) fn in_thread(shared: &Shared, client: &Client, thread: &str, root: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    let (posts, activity) = list(shared, client, thread, Some(root))?;
    crate::sign_in_cards::read_again(shared, &activity);
    crate::ahead::posts(shared, &posts);
    let count = posts.len();
    let side = Side { thread: thread.to_string(), posts: Arc::new(posts), activity };
    shared.state.lock().unwrap().sides.insert(root.to_string(), side);
    crate::open_timer::shown(shared, &crate::Want::Side(thread.to_string(), root.to_string()), started, count);
    Ok(())
}

/// A root held in its channel's posts whose line says no replies: its side thread is the root alone (MB-1125).
pub(crate) fn alone(st: &State, thread: &str, root: &str) -> bool {
    st.posts.get(thread).is_some_and(|ps| ps.iter().any(|p| p.id == root))
        && !st.activity.get(thread).into_iter().flatten().any(|a| {
            a.post.as_option().is_some_and(|p| p.id == root) && a.thread.as_option().is_some_and(|t| t.replies > 0)
        })
}

/// The side thread a post is in: its root's id; None for a main-stream post.
pub(crate) fn root_of(post: &Post) -> Option<&str> {
    post.in_thread.as_option().map(|r| r.id.as_str()).filter(|r| !r.is_empty())
}

/// A post as it came in (core's post.created, or one sent from here), with what's around it when that came too: in the
/// main stream's cache unless it's in a side thread and not `also_in_channel`; in its side thread's, once that's loaded,
/// the root's line up by one. Each once, however often it comes. A side thread still loading is asked for again, so
/// what its load began before has it.
pub(crate) fn keep(shared: &Shared, post: Post, around: Option<PostActivity>) {
    let mut st = shared.state.lock().unwrap();
    let thread = post.channel.id.clone();
    let root = root_of(&post).map(str::to_string);
    if root.is_none() || post.also_in_channel {
        if let Some(list) = st.posts.get_mut(&thread)
            && !list.iter().any(|x| x.id == post.id)
        {
            Arc::make_mut(list).push(post.clone());
        }
        if let (Some(a), Some(list)) = (&around, st.activity.get_mut(&thread)) {
            put(list, a.clone());
        }
    }
    let Some(root) = root else { return };
    count(&mut st, &thread, &root, &post);
    let again = st.asked.contains(&Want::Side(thread.clone(), root.clone()));
    if let Some(side) = st.sides.get_mut(&root) {
        if !side.posts.iter().any(|x| x.id == post.id) {
            Arc::make_mut(&mut side.posts).push(post);
        }
        if let Some(a) = around {
            put(&mut side.activity, a);
        }
    }
    drop(st);
    if again {
        shared.want(Want::Side(thread, root));
    }
}

/// The root's line, one reply more, as core's goes (side_count, side_last_id): its newest, when, who (the latest first,
/// at most 5), and unread when it's someone else's. On the thread's activity, once that's loaded; once for each reply,
/// and not at all for the one core's side.updated already said is its newest.
fn count(st: &mut State, thread: &str, root: &str, post: &Post) {
    if !st.side_counted.insert(post.id.clone()) {
        return;
    }
    let me = st.me_id.clone();
    let Some(list) = st.activity.get_mut(thread) else { return };
    let i = match list.iter().position(|a| a.post.as_option().is_some_and(|p| p.id == root)) {
        Some(i) => i,
        None => {
            list.push(PostActivity { post: post_ref(root).into(), ..Default::default() });
            list.len() - 1
        }
    };
    let side = list[i].thread.get_or_insert_default();
    if side.last_reply.as_option().is_some_and(|l| l.id == post.id) {
        return;
    }
    if side.post.as_option().is_none() {
        side.post = post_ref(root).into();
        side.channel = pb::ChannelRef { id: thread.to_string(), ..Default::default() }.into();
    }
    side.replies += 1;
    side.last_reply = post_ref(&post.id).into();
    side.last_reply_at = post.created_at.clone();
    if let Some(by) = post.author.as_option() {
        side.people.retain(|p| p.id != by.id);
        side.people.insert(0, by.clone());
        side.people.truncate(5);
        if by.id != me {
            side.unread += 1;
        }
    }
}

/// core's side.updated: the root's line as core has it now (none: it has no replies any more), wherever it's shown.
pub(crate) fn side_updated(shared: &Shared, thread: &str, root: &str, line: Option<pb::Thread>) {
    let mut st = shared.state.lock().unwrap();
    let mut found = false;
    let st = &mut *st;
    let lists = st.activity.values_mut().chain(st.sides.values_mut().map(|s| &mut s.activity));
    for a in lists.flat_map(|l| l.iter_mut()).filter(|a| a.post.as_option().is_some_and(|p| p.id == root)) {
        a.thread = line.clone().into();
        found = true;
    }
    if found || line.is_none() {
        return;
    }
    // a root with no line yet: in its thread's, once that's loaded (the event's thread, or the thread it's in here)
    let of = Some(thread.to_string()).filter(|t| !t.is_empty()).or_else(|| {
        st.posts.iter().find(|(_, ps)| ps.iter().any(|p| p.id == root)).map(|(t, _)| t.clone())
    });
    if let Some(list) = of.and_then(|t| st.activity.get_mut(&t)) {
        list.push(PostActivity { post: post_ref(root).into(), thread: line.into(), ..Default::default() });
    }
}

/// A post as it is now (post.edited, a reaction), and what's around it: in place, in the main stream and in the side
/// thread that has it.
pub(crate) fn changed(shared: &Shared, post: Option<Post>, around: Option<PostActivity>) {
    let mut st = shared.state.lock().unwrap();
    let st = &mut *st;
    if let Some(post) = post {
        for list in st.posts.values_mut().chain(st.sides.values_mut().map(|s| &mut s.posts)) {
            if let Some(i) = list.iter().position(|x| x.id == post.id) {
                Arc::make_mut(list)[i] = post.clone();
            }
        }
    }
    let Some(a) = around else { return };
    let Some(id) = a.post.as_option().map(|p| p.id.clone()) else { return };
    for (thread, _) in st.posts.iter().filter(|(_, ps)| ps.iter().any(|p| p.id == id)) {
        if let Some(list) = st.activity.get_mut(thread) {
            put(list, a.clone());
        }
    }
    for side in st.sides.values_mut().filter(|s| s.posts.iter().any(|p| p.id == id)) {
        put(&mut side.activity, a.clone());
    }
}

/// The side threads loaded here that have `post` (a post deleted: those load again).
pub(crate) fn holding(st: &State, post: &str) -> Vec<Want> {
    st.sides.iter().filter(|(_, s)| s.posts.iter().any(|p| p.id == post)).map(|(root, s)| Want::Side(s.thread.clone(), root.clone())).collect()
}

/// `a` in place of the entry for its post, or added.
fn put(list: &mut Vec<PostActivity>, a: PostActivity) {
    let id = a.post.as_option().map(|p| p.id.clone());
    match list.iter_mut().find(|x| x.post.as_option().map(|p| p.id.clone()) == id) {
        Some(slot) => *slot = a,
        None => list.push(a),
    }
}

fn post_ref(id: &str) -> pb::PostRef {
    pb::PostRef { id: id.to_string(), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::{Board, Outgoing, pb};
    use serde_json::{Value, json};

    use crate::{LiveBoard, apply};

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn post(id: &str, by: &str, text: &str, at: &str) -> Value {
        json!({"id": id, "channel": {"id": "ch_1"}, "author": {"id": by, "name": by}, "createdAt": at,
               "blocks": [{"id": format!("block_{id}"), "text": {"markdown": text}}]})
    }

    fn side(id: &str, by: &str, text: &str, at: &str, also: bool) -> Value {
        let mut p = post(id, by, text, at);
        p["inThread"] = json!({"id": "post_1"});
        if also {
            p["alsoInChannel"] = json!(true);
        }
        p
    }

    /// A stand-in core with ch_1: post_1 and post_2 in its main stream, post_1's side thread one reply (post_5) long;
    /// CreatePost answers post_900 as it was asked for (its side thread, `also_in_channel`).
    fn core() -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(|method, path, req| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/posts") && query.contains("in_thread=post_1") => (200, json!({
                    "posts": [post("post_1", "mem_2", "Start.", "2026-11-07T07:00:00Z"),
                              side("post_5", "mem_3", "Aside.", "2026-11-07T07:30:00Z", false)],
                    "activity": [{"post": {"id": "post_5"}, "reactions": [{"emoji": "👀", "by": [{"id": "mem_1"}]}]}],
                    "page": {}})),
                ("GET", r) if r.ends_with("/posts") => (200, crate::in_asked_order(query, json!({
                    "posts": [post("post_1", "mem_2", "Start.", "2026-11-07T07:00:00Z"),
                              post("post_2", "mem_2", "On it.", "2026-11-07T08:00:00Z")],
                    "activity": [{"post": {"id": "post_1"}, "thread": {"post": {"id": "post_1"}, "replies": 1, "lastReply": {"id": "post_5"},
                                  "lastReplyAt": "2026-11-07T07:30:00Z", "people": [{"id": "mem_3"}]}}],
                    "page": {}}))),
                ("POST", r) if r.ends_with("/posts") => {
                    let mut p = post("post_900", "mem_1", req["blocks"][0]["text"]["markdown"].as_str().unwrap_or(""), "2026-11-07T09:00:00Z");
                    for k in ["inThread", "replyTo", "alsoInChannel"] {
                        if !req[k].is_null() {
                            p[k] = req[k].clone();
                        }
                    }
                    (200, json!({"post": p}))
                }
                _ => (200, json!({})),
            }
        })
    }

    fn event(v: Value) -> pb::Event {
        serde_json::from_value(v).unwrap()
    }

    fn created(p: Value) -> pb::Event {
        event(json!({"channel": {"id": "ch_1"}, "postCreated": {"post": p}}))
    }

    fn ids(posts: &[next_board::Post]) -> Vec<&str> {
        posts.iter().map(|p| p.id.as_str()).collect()
    }

    /// post_1's line, as `activity` has it: (count, last, unread, who first)
    fn line(b: &LiveBoard) -> (i32, String, i32, String) {
        let a = b.activity("ch_1").into_iter().find(|a| a.post.as_option().is_some_and(|p| p.id == "post_1")).expect("post_1's activity");
        let s = a.thread.as_option().cloned().unwrap_or_default();
        let first = s.people.first().map(|m| m.id.clone()).unwrap_or_default();
        (s.replies, s.last_reply.as_option().map(|p| p.id.clone()).unwrap_or_default(), s.unread, first)
    }

    fn side_lists(seen: &next_device::stand_in::Seen) -> Vec<String> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains("in_thread=")).map(|(_, p, _)| p.clone()).collect()
    }

    /// A board with ch_1's main stream and post_1's side thread loaded.
    fn loaded() -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("the main stream", || b.posts("ch_1").len() == 2);
        until("the side thread", || b.side_posts("ch_1", "post_1").len() == 2);
        (b, seen)
    }

    #[test]
    fn a_side_thread_loads_the_first_time_its_asked_for_its_root_alone_meanwhile() {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        assert!(b.side_posts("ch_9", "post_77").is_empty(), "a root the board hasn't got: nothing meanwhile");
        until("the main stream", || b.posts("ch_1").len() == 2);
        let v = b.version();
        // meanwhile: the root, from the main stream; asked for once however often it's asked
        assert_eq!(ids(&b.side_posts("ch_1", "post_1")), ["post_1"]);
        assert_eq!(ids(&b.side_posts("ch_1", "post_1")), ["post_1"]);
        until("the side thread", || b.side_posts("ch_1", "post_1").len() == 2);
        assert!(b.version() > v, "the view draws again once it's in");
        let got = b.side_posts("ch_1", "post_1");
        assert_eq!(ids(&got), ["post_1", "post_5"], "the post first, then its replies, oldest first");
        assert_eq!(got[1].in_thread.as_option().map(|r| r.id.as_str()), Some("post_1"));
        let asked: Vec<String> = side_lists(&seen).into_iter().filter(|p| p.contains("in_thread=post_1")).collect();
        assert_eq!(asked.len(), 1, "{asked:?}");
        // by the post alone: core takes a channel or a thread, never both
        assert!(!asked[0].contains("channel") && asked[0].contains("limit=200") && asked[0].contains("order=ORDER_OLDEST"), "{asked:?}");
        // the main stream is as it was, its root's line from core
        assert_eq!(ids(&b.posts("ch_1")), ["post_1", "post_2"]);
        assert_eq!(line(&b), (1, "post_5".into(), 0, "mem_3".into()));
        // what's around the side thread's replies is the thread's too (post_5's reaction)
        let around = b.activity("ch_1");
        assert!(around.iter().any(|a| a.post.as_option().is_some_and(|p| p.id == "post_5") && a.reactions.len() == 1), "{around:?}");
    }

    /// MB-1125: a root with no replies yet opens as itself at once, before core has answered its read, and is
    /// logged as held (`root`); the read still runs behind it, and a reply that lands during it shows once. Nothing
    /// is marked read.
    #[test]
    fn a_root_with_no_replies_opens_at_once_and_a_reply_during_its_read_shows_once() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let (open, reads) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (gate, count) = (open.clone(), reads.clone());
        let mut reply = side("post_8", "mem_4", "First!", "2026-11-07T09:10:00Z", false);
        reply["inThread"] = json!({"id": "post_2"});
        let later = reply.clone();
        let (url, seen) = next_device::stand_in::core_parallel(move |method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", r) if r.ends_with("/posts") && query.contains("in_thread=post_2") => {
                    // the first read began before the reply: it hasn't got it, and answers once the reply has landed
                    let first = count.fetch_add(1, Ordering::SeqCst) == 0;
                    while first && !gate.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    let mut posts = vec![post("post_2", "mem_2", "On it.", "2026-11-07T08:00:00Z")];
                    if !first {
                        posts.push(later.clone());
                    }
                    (200, json!({"posts": posts, "page": {}}))
                }
                ("GET", r) if r.ends_with("/posts") => (200, crate::in_asked_order(query, json!({
                    "posts": [post("post_1", "mem_2", "Start.", "2026-11-07T07:00:00Z"),
                              post("post_2", "mem_2", "On it.", "2026-11-07T08:00:00Z")],
                    "activity": [{"post": {"id": "post_1"}, "thread": {"post": {"id": "post_1"}, "replies": 1}}],
                    "page": {}}))),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("the main stream", || b.posts("ch_1").len() == 2);
        {
            let st = b.shared.state.lock().unwrap();
            assert!(super::alone(&st, "ch_1", "post_2"), "no line, no replies");
            assert!(!super::alone(&st, "ch_1", "post_1"), "a line with a reply: not alone");
            assert!(!super::alone(&st, "ch_1", "post_77"), "not held: not alone");
        }
        // the open: the root, at once, with core's read still unanswered, and no open's wait timed
        assert_eq!(ids(&b.side_posts("ch_1", "post_2")), ["post_2"]);
        until("its read asked", || reads.load(Ordering::SeqCst) == 1);
        assert!(b.shared.asked_at.lock().unwrap().is_empty(), "held: its read isn't an open's wait");
        // a reply lands while the read is out, then the read answers without it
        apply(&b.shared, created(reply));
        open.store(true, Ordering::SeqCst);
        until("the reply, after the read", || b.side_posts("ch_1", "post_2").len() == 2);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(ids(&b.side_posts("ch_1", "post_2")), ["post_2", "post_8"], "once, not lost or doubled");
        let writes: Vec<String> = seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").map(|(m, p, _)| format!("{m} {p}")).collect();
        assert!(writes.is_empty(), "nothing marked read: {writes:?}");
    }

    #[test]
    fn a_side_reply_joins_its_side_thread_and_stays_out_of_the_main_stream() {
        let (b, _) = loaded();
        let v = b.version();
        let reply = side("post_6", "mem_4", "Another aside.", "2026-11-07T09:10:00Z", false);
        apply(&b.shared, created(reply.clone()));
        assert!(b.version() > v);
        assert_eq!(ids(&b.side_posts("ch_1", "post_1")), ["post_1", "post_5", "post_6"]);
        assert_eq!(ids(&b.posts("ch_1")), ["post_1", "post_2"], "not in the main stream");
        assert_eq!(b.post_count("ch_1"), 2);
        // the root's line goes up as core's would: one more, the newest, who, unread (someone else's)
        assert_eq!(line(&b), (2, "post_6".into(), 1, "mem_4".into()));
        // the same event again: once
        apply(&b.shared, created(reply));
        assert_eq!(b.side_posts("ch_1", "post_1").len(), 3);
        assert_eq!(line(&b).0, 2);
        // core's thread.updated says it as core has it
        apply(&b.shared, event(json!({"channel": {"id": "ch_1"}, "threadUpdated": {"thread": {"post": {"id": "post_1"},
            "replies": 2, "lastReply": {"id": "post_6"}, "people": [{"id": "mem_4"}, {"id": "mem_3"}], "unread": 0}}})));
        assert_eq!(line(&b), (2, "post_6".into(), 0, "mem_4".into()));
        // an edit lands in the side thread
        let mut edited = side("post_6", "mem_4", "Edited aside.", "2026-11-07T09:10:00Z", false);
        edited["editedAt"] = json!("2026-11-07T09:11:00Z");
        apply(&b.shared, event(json!({"channel": {"id": "ch_1"}, "postEdited": {"post": edited}})));
        assert_eq!(next_board::post_text(&b.side_posts("ch_1", "post_1")[2]), "Edited aside.");
    }

    #[test]
    fn a_side_reply_sent_also_in_thread_shows_in_both_places() {
        let (b, _) = loaded();
        apply(&b.shared, created(side("post_7", "mem_4", "Everyone should see this.", "2026-11-07T09:20:00Z", true)));
        assert_eq!(ids(&b.side_posts("ch_1", "post_1")), ["post_1", "post_5", "post_7"]);
        assert_eq!(ids(&b.posts("ch_1")), ["post_1", "post_2", "post_7"]);
        assert_eq!(line(&b).0, 2, "counted once");
    }

    #[test]
    fn a_side_reply_to_a_side_thread_not_loaded_waits_for_its_load() {
        let (url, seen) = core();
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        until("the main stream", || b.posts("ch_1").len() == 2);
        apply(&b.shared, created(side("post_6", "mem_4", "Aside.", "2026-11-07T09:10:00Z", false)));
        assert_eq!(ids(&b.posts("ch_1")), ["post_1", "post_2"]);
        assert_eq!(line(&b).0, 2, "its root's line goes up all the same");
        assert!(side_lists(&seen).is_empty(), "nothing loaded for it until it's asked for");
    }

    #[test]
    fn one_sent_from_here_into_a_side_thread_goes_there_once_and_not_in_the_main_stream() {
        let (mut b, seen) = loaded();
        let out = Outgoing { text: "Mine.".into(), in_thread: Some("post_1".into()), reply_to: Some("post_5".into()), ..Default::default() };
        let sent = b.send("ch_1", out).expect("core took it");
        assert_eq!(sent.in_thread.as_option().map(|r| r.id.as_str()), Some("post_1"));
        let asked = seen.lock().unwrap().iter().find(|(m, p, _)| m == "POST" && p.ends_with("/posts")).map(|(_, _, r)| r.clone()).unwrap();
        assert_eq!((asked["inThread"]["id"].as_str(), asked["replyTo"]["id"].as_str()), (Some("post_1"), Some("post_5")));
        assert!(asked.get("channel").is_none() && asked.get("alsoInChannel").is_none(), "in the thread alone: core takes one place: {asked}");
        assert_eq!(asked["blocks"][0]["text"]["markdown"], "Mine.");
        assert_eq!(ids(&b.side_posts("ch_1", "post_1")), ["post_1", "post_5", "post_900"]);
        assert_eq!(ids(&b.posts("ch_1")), ["post_1", "post_2"]);
        assert_eq!(line(&b), (2, "post_900".into(), 0, "mem_1".into()), "yours: not unread");
        // its event comes after: kept once, counted once
        let mut back = side("post_900", "mem_1", "Mine.", "2026-11-07T09:00:00Z", false);
        back["replyTo"] = json!({"id": "post_5"});
        apply(&b.shared, created(back));
        assert_eq!(b.side_posts("ch_1", "post_1").len(), 3);
        assert_eq!(line(&b).0, 2);
        // files can't go up from here yet: nothing is posted without them
        let with_file = Outgoing { text: "See this.".into(), files: vec![next_board::Attachment { name: "a.txt".into(), mime: "text/plain".into(), bytes: 2, source: next_board::Source::Path("/nowhere/a.txt".into()) }], ..Default::default() };
        assert!(b.send("ch_1", with_file).is_err());
    }
}
