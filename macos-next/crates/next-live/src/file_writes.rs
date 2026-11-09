//! Files as writes on core (VEL-46), as the Swift app sends them: DeleteFile {file} (BoardV1+Board.swift's
//! `deleteFile`), and a share as CreatePost {thread, blocks, requestId} (`reply`) or, for a new thread, CreateThread
//! {channel, title, blocks, requestId} (`newThread`), the blocks the words then the file at its version
//! (next_board::file_writes::share_blocks).
//!
//! Each shows here at once, then goes to core on the writer (writes.rs), after the writes made before it. A deletion
//! takes the file out of the posts here that show it and out of the files lists (files.rs); a share puts a post of yours at its thread's end (a new thread
//! first in its channel, its first post the share) until core's own comes. One core turns down is put back (each post
//! as it was unless it's changed since; the shared post, and the thread it made, taken away), and its line ("Couldn't
//! delete it: …", "Couldn't share it: …", core's words) waits for the app.
//!
//! A request (Republish from the Mac, Render a Fresh Preview) is CreateJob {job, requestId} (BoardV1+Board.swift's
//! `newJob`), its job as next_board::file_writes::job makes it. Nothing shows for it here; one core turns down says so
//! ("Couldn't ask the Mac: …").

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use next_board::file_writes::{DELETE_REFUSED, REQUEST_REFUSED, SHARE_REFUSED, ShareTo, job, share_blocks, without_file};
use next_board::{Post, Thread, pb};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Job, send, words};
use crate::{Shared, State, Want, ws};

/// The ids of what shows before core's answer: none of core's look like them.
fn pending_id(kind: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("{kind}_pending_{}", N.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Each post here that shows the file, without it; what each was and what it is now.
fn strip(st: &mut State, file: &str) -> Vec<(Post, Post)> {
    let mut changed = vec![];
    let mut strip_list = |list: &mut Arc<Vec<Post>>| {
        if !list.iter().any(|p| without_file(p, file).is_some()) {
            return;
        }
        for p in Arc::make_mut(list).iter_mut() {
            if let Some(made) = without_file(p, file) {
                changed.push((p.clone(), made.clone()));
                *p = made;
            }
        }
    };
    for list in st.posts.values_mut() {
        strip_list(list);
    }
    for side in st.sides.values_mut() {
        strip_list(&mut side.posts);
    }
    changed
}

/// The posts a turned-down deletion changed, as they were, unless they've changed again since.
fn put_back(st: &mut State, changed: Vec<(Post, Post)>) {
    for (was, made) in changed {
        let lists = st.posts.values_mut().chain(st.sides.values_mut().map(|s| &mut s.posts));
        for list in lists {
            if let Some(i) = list.iter().position(|p| *p == made) {
                Arc::make_mut(list)[i] = was.clone();
            }
        }
    }
}

pub(crate) fn delete(shared: &Arc<Shared>, client: &Client, file: &str) -> Result<(), String> {
    let changed = {
        let mut st = shared.state.lock().unwrap();
        // out of the files lists too (files.rs)
        crate::files::forget(&mut st, file);
        strip(&mut st, file)
    };
    shared.changed();
    let (again, gone) = (shared.clone(), file.to_string());
    send(
        shared,
        client,
        Job {
            method: "DeleteFile",
            req: json!({"file": ws(file)}),
            late: None,
            back: Box::new(move |st, e| {
                put_back(st, changed);
                // the files lists and the file as core has them, read again
                for w in crate::files::kept(st).into_iter().chain([Want::File(gone)]) {
                    again.want(w);
                }
                Some(format!("{DELETE_REFUSED}: {}", words(e)))
            }),
            took: Box::new(|_, _| {}),
        },
    );
    Ok(())
}

/// A machine asked for work (`Board::create_request`): CreateJob on the writer, after the writes before it.
pub(crate) fn request(shared: &Arc<Shared>, client: &Client, kind: &str, params: Value) -> Result<(), String> {
    if kind.is_empty() {
        return Err("Say what to ask the Mac for".into());
    }
    send(
        shared,
        client,
        Job {
            method: "CreateJob",
            req: json!({"job": job(kind, params), "requestId": crate::create::request_id()}),
            late: None,
            back: Box::new(|_, e| Some(format!("{REQUEST_REFUSED}: {}", words(e)))),
            took: Box::new(|_, _| {}),
        },
    );
    Ok(())
}

/// A post of yours as it shows before core's answer.
fn provisional_post(st: &State, id: &str, thread: &str, blocks: &Value) -> Post {
    let now = next_board::iso(next_board::unix_now());
    serde_json::from_value(
        json!({"id": id, "thread": ws(thread), "author": {"id": st.me_id, "name": st.me}, "createdAt": now,
        "blocks": blocks}),
    )
    .expect("a post the API's types read")
}

/// The share's post in its thread's list: core's in place of the one shown before it (or the one shown gone, when
/// core's is there already, from its event).
fn settle_post(st: &mut State, thread: &str, pending: &str, post: Option<Post>) {
    let Some(list) = st.posts.get_mut(thread) else { return };
    let Some(i) = list.iter().position(|p| p.id == pending) else { return };
    let list = Arc::make_mut(list);
    match post {
        Some(p) if !list.iter().any(|x| x.id == p.id) => list[i] = p,
        _ => {
            list.remove(i);
        }
    }
}

/// A new thread's share taken back: the thread shown before core's answer, and its post.
fn drop_thread(st: &mut State, channel: &str, pending: &str) {
    st.posts.remove(pending);
    if let Some(list) = st.threads.get_mut(channel) {
        list.retain(|t| t.id != pending);
    }
}

pub(crate) fn share(
    shared: &Arc<Shared>,
    client: &Client,
    file: &str,
    version: Option<&str>,
    to: ShareTo,
    text: &str,
) -> Result<(), String> {
    let blocks = share_blocks(text.trim(), file, version);
    match to {
        ShareTo::Thread(thread) => {
            let pending = pending_id("post");
            {
                let mut st = shared.state.lock().unwrap();
                let post = provisional_post(&st, &pending, &thread, &blocks);
                // at the thread's end, when its posts are here (else they come with it in them)
                if let Some(list) = st.posts.get_mut(&thread) {
                    Arc::make_mut(list).push(post);
                }
            }
            shared.changed();
            let (t1, p1, t2, p2) = (thread.clone(), pending.clone(), thread.clone(), pending);
            let s = shared.clone();
            send(
                shared,
                client,
                Job {
                    method: "CreatePost",
                    req: json!({"thread": ws(&thread), "blocks": blocks, "requestId": crate::create::request_id()}),
                    late: None,
                    back: Box::new(move |st, e| {
                        settle_post(st, &t1, &p1, None);
                        Some(format!("{SHARE_REFUSED}: {}", words(e)))
                    }),
                    took: Box::new(move |st, v| {
                        let r: pb::CreatePostResponse = serde_json::from_value(v).unwrap_or_default();
                        let refused = (!r.post.is_set())
                            .then(|| r.refused.clone().unwrap_or_else(|| "core refused the post".into()));
                        settle_post(st, &t2, &p2, r.post.into_option());
                        if let Some(why) = refused {
                            st.refused.push(format!("{SHARE_REFUSED}: {why}"));
                        }
                        s.want(Want::Lists);
                    }),
                },
            );
        }
        ShareTo::NewThread { channel, title } => {
            let title = title.trim().to_string();
            if title.is_empty() {
                return Err("Give the new thread a title".into());
            }
            let pending = pending_id("thr");
            {
                let mut st = shared.state.lock().unwrap();
                let now = next_board::iso(next_board::unix_now());
                let preview: String = text.trim().chars().take(90).collect();
                let thread: Thread =
                    serde_json::from_value(json!({"id": pending, "channel": ws(&channel), "title": title,
                    "startedBy": {"id": st.me_id, "name": st.me}, "createdAt": now, "lastPostAt": now, "replies": 0,
                    "preview": if preview.is_empty() { None } else { Some(preview) }}))
                    .expect("a thread the API's types read");
                let post = provisional_post(&st, &pending_id("post"), &pending, &blocks);
                st.threads.entry(channel.clone()).or_default().insert(0, thread);
                st.posts.insert(pending.clone(), Arc::new(vec![post]));
            }
            shared.changed();
            let (c1, p1, c2, p2) = (channel.clone(), pending.clone(), channel.clone(), pending);
            let s = shared.clone();
            send(
                shared,
                client,
                Job {
                    method: "CreateThread",
                    req: json!({"channel": ws(&channel), "title": title, "blocks": blocks, "requestId": crate::create::request_id()}),
                    late: None,
                    back: Box::new(move |st, e| {
                        drop_thread(st, &c1, &p1);
                        Some(format!("{SHARE_REFUSED}: {}", words(e)))
                    }),
                    // core's thread in place of the one shown, then its channel's threads read again
                    took: Box::new(move |st, v| {
                        let r: pb::CreateThreadResponse = serde_json::from_value(v).unwrap_or_default();
                        st.posts.remove(&p2);
                        let list = st.threads.entry(c2.clone()).or_default();
                        let at = list.iter().position(|t| t.id == p2);
                        match (at, r.thread.into_option()) {
                            (Some(i), Some(t)) if !list.iter().any(|x| x.id == t.id) => list[i] = t,
                            (Some(i), _) => {
                                list.remove(i);
                            }
                            _ => {}
                        }
                        s.want(Want::Lists);
                        s.want(Want::Threads(c2));
                    }),
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::{Board, ShareTo};
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// A stand-in core with #pm-velocity's Planning thread: two posts, the second showing file_7 and file_8. It takes
    /// writes a moment after they're asked (to see them shown before), or with `refuse` turns them down.
    fn core(refuse: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, req| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let files = json!({"files": {"files": [{"file": {"id": "file_7"}, "version": {"id": "ver_70"}}, {"file": {"id": "file_8"}}]}});
            match (method, route) {
                ("GET", "/v1/me") => {
                    (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}}))
                }
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    (200, json!({"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]}))
                }
                ("GET", "/v1/workspaces/ws_1/threads") => {
                    (200, json!({"threads": [{"id": "thr_9", "title": "Planning", "channel": {"id": "ch_2"}}]}))
                }
                ("GET", "/v1/workspaces/ws_1/posts") => (
                    200,
                    crate::in_asked_order(query, json!({"posts": [
                    {"id": "post_1", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "first"}}]},
                    {"id": "post_2", "thread": {"id": "thr_9"}, "author": {"id": "mem_5", "name": "velocity"}, "blocks": [{"text": {"markdown": "the renders"}}, files]}]})),
                ),
                (_, r)
                    if r.contains("/files/")
                        || r == "/v1/workspaces/ws_1/posts"
                        || r == "/v1/workspaces/ws_1/threads"
                        || r == "/v1/workspaces/ws_1/jobs" =>
                {
                    std::thread::sleep(Duration::from_millis(150));
                    if refuse.load(Ordering::SeqCst) {
                        return (
                            403,
                            json!({"error": {"code": "permission_denied", "message": "only its uploader or an admin"}}),
                        );
                    }
                    match r {
                        "/v1/workspaces/ws_1/posts" => (
                            201,
                            json!({"post": {"id": "post_3", "thread": {"id": "thr_9"},
                            "author": {"id": "mem_1", "name": "james"}, "blocks": req["blocks"]}}),
                        ),
                        "/v1/workspaces/ws_1/threads" => {
                            (201, json!({"thread": {"id": "thr_77", "channel": req["channel"], "title": req["title"]}}))
                        }
                        "/v1/workspaces/ws_1/jobs" => (201, json!({"job": {"id": "job_5", "kind": req["job"]["kind"]}})),
                        _ => (200, json!({})),
                    }
                }
                _ => (200, json!({})),
            }
        })
    }

    fn writes(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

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

    /// The files a post shows, by id.
    fn files(p: &next_board::Post) -> Vec<String> {
        serde_json::to_value(&p.blocks)
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|b| b["files"]["files"].as_array().cloned().unwrap_or_default())
            .filter_map(|f| f["file"]["id"].as_str().map(str::to_string))
            .collect()
    }

    #[test]
    fn a_deletion_takes_the_file_from_posts_at_once_then_core_hears_deletefile() {
        let (mut b, seen, _) = board();
        assert_eq!(files(&b.posts("thr_9")[1]), ["file_7", "file_8"]);
        b.delete_file("file_7").unwrap();
        assert_eq!(files(&b.posts("thr_9")[1]), ["file_8"], "gone from its post at once");
        assert!(writes(&seen).is_empty(), "before core's heard");
        until("DeleteFile", || !writes(&seen).is_empty());
        let (m, path, _) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("DELETE", "/v1/workspaces/ws_1/files/file_7"));
        // the last file of a post's Files block: the block goes
        b.delete_file("file_8").unwrap();
        let p = &b.posts("thr_9")[1];
        assert_eq!((files(p).len(), p.blocks.len()), (0, 1), "the words stay");
        until("both", || writes(&seen).len() == 2);
        std::thread::sleep(Duration::from_millis(50));
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_deletion_core_turns_down_puts_the_file_back_on_its_post_saying_why() {
        let (mut b, _seen, refuse) = board();
        let before = b.posts("thr_9");
        refuse.store(true, Ordering::SeqCst);
        b.delete_file("file_7").unwrap();
        assert_eq!(files(&b.posts("thr_9")[1]), ["file_8"], "at once");
        until("put back", || b.posts("thr_9") == before);
        assert_eq!(b.take_refused(), ["Couldn't delete it: only its uploader or an admin"]);
    }

    #[test]
    fn a_share_shows_at_the_threads_end_at_once_and_goes_as_createpost_with_the_words_and_the_file() {
        let (mut b, seen, _) = board();
        b.share_file("file_7", Some("ver_71"), ShareTo::Thread("thr_9".into()), " Look at this ").unwrap();
        let posts = b.posts("thr_9");
        assert_eq!(posts.len(), 3, "at once");
        assert_eq!(
            (posts[2].author.as_option().map(|a| a.name.as_str()), files(&posts[2])),
            (Some("james"), vec!["file_7".to_string()])
        );
        until("CreatePost", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/posts"));
        assert_eq!(body["thread"], json!({"id": "thr_9"}));
        assert_eq!(
            body["blocks"],
            json!([{"text": {"markdown": "Look at this"}}, {"files": {"files": [{"file": {"id": "file_7"}, "version": {"id": "ver_71"}}]}}])
        );
        assert_eq!(body["requestId"].as_str().map(str::len), Some(32), "a retry's key: {body}");
        until("core's post in its place", || b.posts("thr_9").last().map(|p| p.id.clone()) == Some("post_3".into()));
        assert_eq!(b.posts("thr_9").len(), 3, "once");
        assert!(b.take_refused().is_empty());
    }

    #[test]
    fn a_share_to_a_new_thread_shows_first_in_its_channel_and_goes_as_createthread() {
        let (mut b, seen, _) = board();
        b.share_file("file_8", None, ShareTo::NewThread { channel: "ch_2".into(), title: " Renders ".into() }, "")
            .unwrap();
        let t = b.threads("ch_2")[0].clone();
        assert_eq!(t.title, "Renders", "first in its channel at once");
        assert_eq!(files(&b.posts(&t.id)[0]), ["file_8"], "its first post the share");
        until("CreateThread", || !writes(&seen).is_empty());
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/threads"));
        assert_eq!((body["channel"].clone(), body["title"].clone()), (json!({"id": "ch_2"}), json!("Renders")));
        assert_eq!(
            body["blocks"],
            json!([{"files": {"files": [{"file": {"id": "file_8"}}]}}]),
            "no words: the file alone"
        );
        until("core's thread in its place", || b.threads("ch_2").iter().any(|t| t.id == "thr_77"));
        assert!(!b.threads("ch_2").iter().any(|x| x.id == t.id), "the one shown before, gone");
        // a title of spaces: nothing sent
        assert!(
            b.share_file("file_8", None, ShareTo::NewThread { channel: "ch_2".into(), title: " ".into() }, "").is_err()
        );
    }

    #[test]
    fn a_request_goes_as_createjob_with_its_kinds_params_and_a_refusal_says_so() {
        let (mut b, seen, refuse) = board();
        b.create_request("publish", json!({"path": "renders/render.jpg"})).unwrap();
        b.create_request("resolve_render", json!({"timeline": "Edit 3"})).unwrap();
        until("both CreateJobs", || writes(&seen).len() == 2);
        let (m, path, body) = writes(&seen)[0].clone();
        assert_eq!((m.as_str(), path.as_str()), ("POST", "/v1/workspaces/ws_1/jobs"));
        assert_eq!(body["job"], json!({"kind": "publish", "params": {"publish": {"path": "renders/render.jpg"}}}));
        assert_eq!(body["requestId"].as_str().map(str::len), Some(32), "a retry's key: {body}");
        assert_eq!(
            writes(&seen)[1].2["job"],
            json!({"kind": "resolve_render", "params": {"extension": {"timeline": "Edit 3"}}}),
            "after the first, in order"
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(b.take_refused().is_empty(), "core took both");
        refuse.store(true, Ordering::SeqCst);
        b.create_request("publish", json!({"path": "renders/render.jpg"})).unwrap();
        until("the refusal", || writes(&seen).len() == 3);
        until("its line", || !b.shared.state.lock().unwrap().refused.is_empty());
        assert_eq!(b.take_refused(), ["Couldn't ask the Mac: only its uploader or an admin"]);
        assert_eq!(b.create_request("", json!({})), Err("Say what to ask the Mac for".into()));
    }

    #[test]
    fn a_files_address_is_on_the_board_it_opened() {
        let (b, _seen, _) = board();
        let addr = b.address.clone();
        assert!(addr.starts_with("http://127.0.0.1:"), "{addr}");
        assert_eq!(b.web_url("/media/abc"), Some(format!("{addr}/media/abc")));
        assert_eq!(b.web_url("https://bucket.example/x").as_deref(), Some("https://bucket.example/x"));
    }

    #[test]
    fn a_share_core_turns_down_is_taken_back_saying_why() {
        let (mut b, seen, refuse) = board();
        refuse.store(true, Ordering::SeqCst);
        b.share_file("file_7", None, ShareTo::Thread("thr_9".into()), "").unwrap();
        b.share_file("file_7", None, ShareTo::NewThread { channel: "ch_2".into(), title: "Renders".into() }, "Look")
            .unwrap();
        assert_eq!((b.posts("thr_9").len(), b.threads("ch_2").len()), (3, 2), "both at once");
        until("both answers", || {
            writes(&seen).len() == 2 && b.posts("thr_9").len() == 2 && b.threads("ch_2").len() == 1
        });
        assert_eq!(b.take_refused(), ["Couldn't share it: only its uploader or an admin"; 2]);
    }
}
