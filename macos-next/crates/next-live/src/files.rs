//! Files on a live board, read as the Swift app reads them: a channel's files (ListChannelFiles), and a file with its notes and the posts it's on (GetFile and ListNotes together, as API's `asset`;
//! ListFilePosts every page, as `assetMessages`). Each is asked for the first time a screen wants it, then kept; asked
//! again when a post comes into, changes or goes from a thread whose files are kept. A reload reads the threads' files
//! again and lets the files go, each read again when a screen next asks (Swift reads the open one each time it shows).
//! Core sends no events for files or notes.


use next_board::pb;
use pointman_client::Client;
use serde_json::{Value, json};

use crate::{Shared, State, Want, call, call_as, ws};

/// A file as it was last read: None when core didn't give it (gone, or not yours), with its notes in core's order (time
/// order, those without a timecode last) and the posts it's on, newest first.
#[derive(Clone, Default)]
pub(crate) struct Read {
    pub file: Option<pb::File>,
    pub notes: Vec<pb::Note>,
    pub posts: Vec<pb::FilePost>,
}

/// Core's largest pages: 500 notes a call (ListNotes), 50 posts (ListFilePosts refuses more: "page.limit: from 1 to
/// 50"; Swift asks 200).
const NOTES_PAGE: i32 = 500;
const POSTS_PAGE: i32 = 50;
/// The most pages read of either (a file on 2,500 posts is 50 calls).
const MOST_PAGES: usize = 50;

/// A channel's files (Want::ThreadFiles: ListChannelFiles). A channel core says isn't there (404, or 403: not yours) is kept with none, so
/// it isn't asked again until a reload: a failed read is a change, and a screen showing the thread asks on every change
/// (VEL-159: a request a second). Core not answering is an error, and it's asked again.
pub(crate) fn thread_files_of(shared: &Shared, client: &Client, thread: &str) -> Result<(), String> {
    let got: pb::ListChannelFilesResponse = match call_as(client, "ListChannelFiles", json!({"channel": ws(thread)})) {
        Ok(got) => got,
        Err(pointman_client::Error::Status { status: 403 | 404, .. }) => pb::ListChannelFilesResponse::default(),
        Err(e) => return Err(e.to_string()),
    };
    shared.state.lock().unwrap().thread_files.insert(thread.to_string(), got);
    Ok(())
}

/// A file, its notes and the posts it's on (Want::File). A file core says isn't there (404, or 403: not yours) is kept
/// as gone, so it isn't asked again until a reload; core not answering is an error, and it's asked again. Its notes or
/// posts not coming leaves them empty, the file still shown.
pub(crate) fn file_of(shared: &Shared, client: &Client, file: &str) -> Result<(), String> {
    let got = futures::executor::block_on(client.call::<Value, pb::GetFileResponse>("GetFile", &json!({"file": ws(file)})));
    let read = match got {
        Ok(got) => {
            let linked = got.linked.as_option().cloned().unwrap_or_default();
            let mut notes = every(client, "ListNotes", file, NOTES_PAGE, |r: pb::ListNotesResponse| {
                let next = r.page.next.clone();
                (r.notes, r.linked.into_option(), next)
            })
            .unwrap_or_else(|e| {
                eprintln!("pointman-next: {file}'s notes: {e}");
                (vec![], pb::Linked::default())
            });
            let mut posts = every(client, "ListFilePosts", file, POSTS_PAGE, |r: pb::ListFilePostsResponse| {
                let next = r.page.next.clone();
                (r.file_posts, r.linked.into_option(), next)
            })
            .unwrap_or_else(|e| {
                eprintln!("pointman-next: the posts {file} is on: {e}");
                (vec![], pb::Linked::default())
            });
            // authors core gave by id alone, by their handles
            let members = [&linked.members[..], &notes.1.members[..], &posts.1.members[..]].concat();
            for n in &mut notes.0 {
                name(n.author.as_option_mut(), &members);
            }
            for p in &mut posts.0 {
                if let Some(post) = p.post.as_option_mut() {
                    name(post.author.as_option_mut(), &members);
                }
            }
            Read { file: got.file.into_option(), notes: notes.0, posts: posts.0 }
        }
        Err(pointman_client::Error::Status { status: 403 | 404, .. }) => Read::default(),
        Err(e) => return Err(e.to_string()),
    };
    shared.state.lock().unwrap().files.insert(file.to_string(), read);
    Ok(())
}

/// Every page of a list about `file`: what each page gives, and what the pages link, together.
fn every<R: serde::de::DeserializeOwned, T>(
    client: &Client,
    method: &str,
    file: &str,
    limit: i32,
    take: impl Fn(R) -> (Vec<T>, Option<pb::Linked>, Option<String>),
) -> Result<(Vec<T>, pb::Linked), String> {
    let (mut all, mut linked) = (vec![], pb::Linked::default());
    let mut after: Option<String> = None;
    for _ in 0..MOST_PAGES {
        let mut page = json!({"limit": limit});
        if let Some(a) = &after {
            page["after"] = json!(a);
        }
        let (items, l, next) = take(call(client, method, json!({"file": ws(file), "page": page}))?);
        all.extend(items);
        if let Some(l) = l {
            linked.members.extend(l.members);
        }
        match next {
            Some(n) if !n.is_empty() => after = Some(n),
            _ => break,
        }
    }
    Ok((all, linked))
}

/// A member core gave by id alone, by their handle (else their name) from what the answer links.
fn name(who: Option<&mut pb::MemberRef>, members: &[pb::MemberSummary]) {
    let Some(r) = who.filter(|r| r.name.is_empty()) else { return };
    if let Some(m) = members.iter().find(|m| m.id == r.id) {
        r.name = if m.handle.is_empty() { m.name.clone() } else { m.handle.clone() };
    }
}

/// What a reload reads again: every thread's files read so far. The files read are let go, to be read when next asked.
pub(crate) fn reload(st: &mut State) -> Vec<Want> {
    st.files.clear();
    kept(st)
}

/// Every thread's files read so far.
pub(crate) fn kept(st: &State) -> Vec<Want> {
    st.thread_files.keys().map(|t| Want::ThreadFiles(t.clone())).collect()
}

/// A post came into `thread` or went from it: its files again, if they're kept, and each file it shows (a new version,
/// another post it's on).
pub(crate) fn post_moved(shared: &Shared, thread: &str, post: Option<&pb::Post>) {
    let thread = post.map(|p| p.channel.id.as_str()).filter(|t| thread.is_empty() && !t.is_empty()).unwrap_or(thread);
    let again: Vec<Want> = {
        let st = shared.state.lock().unwrap();
        let mut again = vec![];
        if st.thread_files.contains_key(thread) {
            again.push(Want::ThreadFiles(thread.to_string()));
        }
        for (f, _) in post.into_iter().flat_map(next_board::files::attached) {
            if st.files.contains_key(&f) {
                again.push(Want::File(f));
            }
        }
        again
    };
    for w in again {
        shared.want(w);
    }
}

/// A file deleted from here: out of every thread's files and gone as a file at once (file_writes.rs). Turned down by
/// core: the threads' files and it read again.
pub(crate) fn forget(st: &mut State, file: &str) {
    for got in st.thread_files.values_mut() {
        got.channel_files.retain(|tf| tf.file.as_option().is_none_or(|f| f.id != file));
    }
    if let Some(read) = st.files.get_mut(file) {
        *read = Read::default();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The stand-in's switches: a second render on the thread, file_7 gone from core, deletes turned down.
    #[derive(Clone, Default)]
    struct Core {
        second: Arc<AtomicBool>,
        gone: Arc<AtomicBool>,
        refuse: Arc<AtomicBool>,
    }

    fn summary(id: &str, ver: &str, name: &str) -> Value {
        json!({"id": id, "name": name, "kind": "FILE_KIND_IMAGE", "version": {"id": ver},
            "renditions": [{"role": "image", "mime": "image/jpeg", "sha256": "ab", "url": format!("/media/{id}"), "name": name}]})
    }

    /// A stand-in core with ch_9's files (file_7, then file_8 too once `second`), file_7 with two versions, three notes
    /// over two pages (their authors by id alone) and the post it's on.
    fn core(c: Core) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let ws = "/v1/workspaces/ws_1";
            match (method, route.strip_prefix(ws).unwrap_or(route)) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/channels/ch_9/files") => {
                    let mut tf = vec![json!({"file": {"id": "file_7"}, "version": {"id": "ver_71"}, "post": {"id": "post_2"}})];
                    let mut files = vec![summary("file_7", "ver_71", "render.jpg")];
                    if c.second.load(Ordering::SeqCst) {
                        tf.push(json!({"file": {"id": "file_8"}, "version": {"id": "ver_80"}, "post": {"id": "post_3"}}));
                        files.push(summary("file_8", "ver_80", "cut.jpg"));
                    }
                    (200, json!({"channelFiles": tf, "linked": {"files": files}}))
                }
                ("GET", "/files/file_7") if c.gone.load(Ordering::SeqCst) => {
                    (404, json!({"error": {"code": "not_found", "message": "no such file"}}))
                }
                ("GET", "/files/file_7") => (
                    200,
                    json!({"file": {"id": "file_7", "name": "render.jpg", "kind": "FILE_KIND_IMAGE", "openNotes": 2,
                        "latest": {"id": "ver_72"},
                        "versions": [{"id": "ver_72", "number": 2, "renditions": [{"role": "image", "sha256": "cd", "url": "/media/v2", "name": "render-v2.jpg"}]},
                                     {"id": "ver_71", "number": 1, "renditions": [{"role": "image", "sha256": "ab", "url": "/media/v1", "name": "render.jpg"}]}]}}),
                ),
                ("GET", "/files/file_404") => (404, json!({"error": {"code": "not_found", "message": "no such file"}})),
                ("GET", "/channels/ch_404/files") => (404, json!({"error": {"code": "not_found", "message": "no such thread"}})),
                ("GET", "/channels/ch_403/files") => {
                    (403, json!({"error": {"code": "permission_denied", "message": "not a member of this thread"}}))
                }
                // core's answer to no thread, as James's Next got it (VEL-159)
                ("GET", "/channels//files") => (404, json!({"error": {"code": "not_found", "message": "no such thread"}})),
                ("GET", "/notes") if query.contains("after=n2") => (
                    200,
                    json!({"notes": [{"id": "note_3", "file": {"id": "file_7"}, "text": "no time", "author": {"id": "mem_5"}}],
                        "linked": {"members": [{"id": "mem_5", "handle": "velocity", "name": "Velocity"}]}}),
                ),
                ("GET", "/notes") => (
                    200,
                    json!({"notes": [{"id": "note_1", "file": {"id": "file_7"}, "text": "halo", "timecode": "1s", "author": {"id": "mem_2"}},
                                     {"id": "note_2", "file": {"id": "file_7"}, "text": "brighter", "timecode": "2s", "author": {"id": "mem_5", "name": "velocity"}}],
                        "page": {"next": "n2"},
                        "linked": {"members": [{"id": "mem_2", "handle": "james", "name": "James"}]}}),
                ),
                ("GET", "/files/file_7/posts") => (
                    200,
                    json!({"filePosts": [{"post": {"id": "post_2", "channel": {"id": "ch_9"}, "author": {"id": "mem_5"}},
                                          "channel": {"id": "ch_9", "kind": "KIND_CHANNEL", "name": "Planning"}}],
                        "linked": {"members": [{"id": "mem_5", "handle": "velocity"}]}}),
                ),
                ("DELETE", "/files/file_7") => {
                    std::thread::sleep(Duration::from_millis(150));
                    if c.refuse.load(Ordering::SeqCst) {
                        (403, json!({"error": {"code": "permission_denied", "message": "only its uploader or an admin"}}))
                    } else {
                        c.gone.store(true, Ordering::SeqCst);
                        (200, json!({}))
                    }
                }
                _ => (200, json!({})),
            }
        })
    }

    fn reads(seen: &next_device::stand_in::Seen, part: &str) -> Vec<String> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "GET" && p.contains(part)).map(|(_, p, _)| p.clone()).collect()
    }

    fn board(c: &Core) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core(c.clone());
        let b = LiveBoard::open(&url, "tok");
        until("the first load", || b.loaded());
        (b, seen)
    }

    fn ids(b: &LiveBoard) -> Vec<String> {
        b.thread_files("ch_9").channel_files.iter().map(|tf| tf.file.id.clone()).collect()
    }

    #[test]
    fn a_threads_files_and_a_file_with_its_notes_and_posts_come_when_asked() {
        let c = Core::default();
        let (b, seen) = board(&c);
        assert!(ids(&b).is_empty(), "not read yet: asked for");
        until("the thread's files", || !ids(&b).is_empty());
        assert_eq!(ids(&b), ["file_7"]);
        let got = b.thread_files("ch_9");
        assert_eq!(got.linked.files[0].name, "render.jpg", "with their summaries");
        assert_eq!(got.channel_files[0].post.id, "post_2");
        assert_eq!(b.file("file_7"), None, "not read yet");
        until("the file", || b.file("file_7").is_some());
        let f = b.file("file_7").unwrap();
        assert_eq!((f.name.as_str(), f.versions.len(), f.open_notes), ("render.jpg", 2, 2));
        let notes: Vec<(String, String)> = b.notes("file_7").iter().map(|n| (n.text.clone(), n.author.name.clone())).collect();
        assert_eq!(
            notes,
            [("halo".into(), "james".into()), ("brighter".into(), "velocity".into()), ("no time".into(), "velocity".into())],
            "both pages, in core's order, authors by handle"
        );
        let posts = b.file_posts("file_7");
        assert_eq!(posts.len(), 1);
        assert_eq!((posts[0].post.id.as_str(), posts[0].channel.name.as_deref()), ("post_2", Some("Planning")));
        assert_eq!(posts[0].post.author.name, "velocity", "named from linked");
        // asked again and again (each frame): read once
        for _ in 0..5 {
            b.thread_files("ch_9");
            b.file("file_7");
            b.notes("file_7");
            b.file_posts("file_7");
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reads(&seen, "/channels/ch_9/files").len(), 1);
        assert_eq!(reads(&seen, "/files/file_7").len(), 2, "GetFile and ListFilePosts: {:?}", reads(&seen, "/files/file_7"));
        let notes = reads(&seen, "/notes");
        assert_eq!(notes.len(), 2, "two pages");
        assert!(notes[0].contains("file=file_7") && notes[0].contains("limit=500"), "{notes:?}");
        assert!(notes[1].contains("after=n2"), "{notes:?}");
        assert!(reads(&seen, "/files/file_7/posts")[0].contains("limit=50"), "core's most a page");
    }

    #[test]
    fn a_file_core_hasnt_got_is_gone_and_not_asked_again() {
        let (b, seen) = board(&Core::default());
        assert_eq!(b.file("file_404"), None);
        until("its answer", || b.shared.state.lock().unwrap().files.contains_key("file_404"));
        assert_eq!(b.file("file_404"), None);
        assert!(b.notes("file_404").is_empty() && b.file_posts("file_404").is_empty());
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reads(&seen, "/files/file_404").len(), 1, "once");
        assert!(reads(&seen, "/notes").is_empty(), "no notes asked of a file that isn't there");
    }

    fn thread_reads(seen: &next_device::stand_in::Seen) -> Vec<String> {
        reads(seen, "/files").into_iter().filter(|p| p.contains("/channels/")).collect()
    }

    /// VEL-159: a thread core hasn't got (or won't show) is read once and kept with no files, though a screen showing
    /// it asks on every change of the board, its own failed read one of them.
    #[test]
    fn a_thread_core_hasnt_got_is_asked_once() {
        let (b, seen) = board(&Core::default());
        for t in ["ch_404", "ch_403"] {
            assert!(b.thread_files(t).channel_files.is_empty());
            until("its answer", || b.shared.state.lock().unwrap().thread_files.contains_key(t));
        }
        // the Files screen's board_moved: asked again each time anything changes
        for _ in 0..10 {
            for t in ["ch_404", "ch_403"] {
                assert!(b.thread_files(t).channel_files.is_empty(), "{t}: none");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reads(&seen, "/channels/ch_404/files").len(), 1, "once");
        assert_eq!(reads(&seen, "/channels/ch_403/files").len(), 1, "once");
    }

    /// VEL-159: no thread (a Files screen or file panel made before any thread was open) asks core nothing, however
    /// often it's asked for.
    #[test]
    fn no_thread_asks_core_nothing() {
        let (b, seen) = board(&Core::default());
        for _ in 0..10 {
            assert!(b.thread_files("").channel_files.is_empty());
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(300));
        assert!(thread_reads(&seen).is_empty(), "no thread's files asked for: {:?}", thread_reads(&seen));
        assert!(!b.shared.state.lock().unwrap().thread_files.contains_key(""), "nothing kept for no thread");
    }

    #[test]
    fn a_post_in_the_thread_or_a_reload_reads_them_again() {
        let c = Core::default();
        let (mut b, seen) = board(&c);
        until("the thread's files", || !ids(&b).is_empty());
        until("the file", || b.file("file_7").is_some());
        // a post with file_8 comes in: the thread's files again (core sends no event for files)
        c.second.store(true, Ordering::SeqCst);
        let event: next_board::pb::Event = serde_json::from_value(json!({"channel": {"id": "ch_9"}, "postCreated": {"post": {
            "id": "post_3", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"},
            "blocks": [{"files": {"files": [{"file": {"id": "file_8"}}, {"file": {"id": "file_7"}}]}}]}}}))
        .unwrap();
        crate::apply(&b.shared, event);
        until("file_8 in the list", || ids(&b) == ["file_7", "file_8"]);
        until("file_7 read again: another post shows it", || reads(&seen, "/files/file_7/posts").len() == 2);
        // a post in a thread whose files nobody's read: nothing
        let before = seen.lock().unwrap().len();
        let event: next_board::pb::Event =
            serde_json::from_value(json!({"channel": {"id": "ch_1"}, "postCreated": {"post": {"id": "post_9", "channel": {"id": "ch_1"}}}}))
                .unwrap();
        crate::apply(&b.shared, event);
        std::thread::sleep(Duration::from_millis(400));
        assert!(
            seen.lock().unwrap()[before..].iter().all(|(_, p, _)| !p.contains("/files")),
            "no file read for ch_1"
        );
        // a reload: the thread's files again; the file let go, and read again when it's next asked for
        let (t, f) = (reads(&seen, "/channels/ch_9/files").len(), reads(&seen, "/notes").len());
        b.refresh();
        until("the thread's files again", || reads(&seen, "/channels/ch_9/files").len() > t);
        until("the file let go", || !b.shared.state.lock().unwrap().files.contains_key("file_7"));
        assert_eq!(reads(&seen, "/notes").len(), f, "not read till it's asked for");
        b.file("file_7");
        until("read again when asked", || reads(&seen, "/notes").len() > f && b.file("file_7").is_some());
    }

    #[test]
    fn a_deleted_file_leaves_the_lists_at_once_and_comes_back_when_core_turns_it_down() {
        let c = Core::default();
        let (mut b, _) = board(&c);
        until("the thread's files", || !ids(&b).is_empty());
        until("the file", || b.file("file_7").is_some());
        c.refuse.store(true, Ordering::SeqCst);
        b.delete_file("file_7").unwrap();
        assert!(ids(&b).is_empty(), "out of the thread's files at once");
        assert_eq!(b.file("file_7"), None, "and gone as a file");
        until("core's refusal", || !b.shared.state.lock().unwrap().refused.is_empty());
        until("back in the list", || ids(&b) == ["file_7"]);
        until("and a file again", || b.file("file_7").is_some());
        assert_eq!(b.take_refused(), ["Couldn't delete it: only its uploader or an admin"]);
        // taken: gone, and stays gone when read again
        c.refuse.store(false, Ordering::SeqCst);
        b.delete_file("file_7").unwrap();
        assert!(ids(&b).is_empty());
        until("core's answer", || c.gone.load(Ordering::SeqCst));
        b.refresh();
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(b.file("file_7"), None, "core says it's gone");
    }
}
