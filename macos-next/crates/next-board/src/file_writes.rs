//! Files as writes (VEL-46): Files' Share to a Thread… and Delete from Board…, as the Swift app has them.
//!
//! Share (iOS's ShareToThreadSheet, BoardViews.swift) posts the file, at the version shown, with a few words if there
//! are any: a post in one of a channel's threads (CreatePost), or a new thread whose first post has it (CreateThread).
//! Its blocks are Swift's `BoardV1.blocks(text:files:)`: the words, then the file; here the file names its version
//! too, so the post shows the one that was open.
//!
//! Delete (the Mac's Delete from Board…, AssetDetailView.swift) deletes the file, every version and note, and its place
//! in posts (DeleteFile). The files on the Mac aren't touched: its folder only stops saying it's on the board.
//!
//! Each shows at once: the shared post in its thread, the deleted file gone from the files lists and from posts' files.
//! Core is told after. One it turns down is put back, unless it's been changed again since, and its line ("Couldn't
//! share it: …", "Couldn't delete it: …", in core's words) waits in `take_refused`.
//!
//! Republish from the Mac and Render a Fresh Preview (the Mac's More menu, AssetDetailView.swift's `request`) ask a
//! machine for work: CreateJob with `publish {path}` or `resolve_render {timeline}` (`job`, as Swift's
//! `BoardV1.jobParams` makes it). Nothing shows for one until its file comes; one core turns down says so ("Couldn't
//! ask the Mac: …").

use serde_json::{Value, json};

use crate::pb::__buffa::oneof::block::Family as F;
use crate::writes::Back;
use crate::{Board, FixtureBoard, Post, Thread, files, from, iso, unix_now};

/// Where a file is shared: one of a channel's threads, or a new thread in a channel with this title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareTo {
    Thread(String),
    NewThread { channel: String, title: String },
}

/// The start of a share's line when core turns it down: "Couldn't share it: …"
pub const SHARE_REFUSED: &str = "Couldn't share it";
/// The start of a deletion's line when core turns it down: "Couldn't delete it: …"
pub const DELETE_REFUSED: &str = "Couldn't delete it";
/// A file the board hasn't got (deleted, or never there).
pub const NOT_ON_BOARD: &str = "That file isn't on the board";
/// The start of a request's line when core turns it down: "Couldn't ask the Mac: …"
pub const REQUEST_REFUSED: &str = "Couldn't ask the Mac";

/// A job as CreateJob takes it (Swift's `BoardV1.jobParams`): its kind, and its params under the kind's own message
/// (`publish`, `rescan`), or `extension` for an extension's command (`resolve_render`).
pub fn job(kind: &str, params: Value) -> Value {
    let member = if matches!(kind, "publish" | "rescan") { kind } else { "extension" };
    json!({"kind": kind, "params": {member: params}})
}

/// An address as a browser opens it (Swift's `URL(string:relativeTo:)` on the board's address): a whole one as it is,
/// a path from the root on the board's scheme and host, any other on its address. None: no address, or nothing to open.
pub fn absolute(board: &str, url: &str) -> Option<String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        return Some(url.to_string());
    }
    if url.is_empty() || !(board.starts_with("https://") || board.starts_with("http://")) {
        return None;
    }
    let base = board.trim_end_matches('/');
    if let Some(path) = url.strip_prefix('/') {
        let after = base.find("://").map(|i| i + 3).unwrap_or(0);
        let origin = base[after..].find('/').map(|i| &base[..after + i]).unwrap_or(base);
        return Some(format!("{origin}/{path}"));
    }
    Some(format!("{base}/{url}"))
}

/// A share's blocks, as core takes them in CreatePost and CreateThread: the words (none when there are none), then the
/// file at its version (the latest when None).
pub fn share_blocks(text: &str, file: &str, version: Option<&str>) -> Value {
    let mut blocks = vec![];
    if !text.is_empty() {
        blocks.push(json!({"text": {"markdown": text}}));
    }
    let mut f = json!({"file": {"id": file}});
    if let Some(v) = version {
        f["version"] = json!({"id": v});
    }
    blocks.push(json!({"files": {"files": [f]}}));
    Value::Array(blocks)
}

/// The post as it is once the file's gone from it (its Files blocks without it, one left empty gone); None: the post
/// doesn't show the file.
pub fn without_file(post: &Post, file: &str) -> Option<Post> {
    let names = |f: &crate::pb::files::FileRef| f.file.as_option().is_some_and(|r| r.id == file);
    if !post.blocks.iter().any(|b| matches!(&b.family, Some(F::Files(f)) if f.files.iter().any(names))) {
        return None;
    }
    let mut p = post.clone();
    for b in p.blocks.iter_mut() {
        if let Some(F::Files(f)) = &mut b.family {
            f.files.retain(|x| !names(x));
        }
    }
    p.blocks.retain(|b| !matches!(&b.family, Some(F::Files(f)) if f.files.is_empty()));
    Some(p)
}

/// What a deletion changed, to put back.
#[derive(Debug)]
pub(crate) struct Deleted {
    file: String,
    removed: files::Removed,
    /// the posts that showed it: (as they were, as the deletion left them)
    posts: Vec<(Post, Post)>,
}

/// What a share made, to take back: its post in its thread, and the thread when the share made it (in this channel).
#[derive(Debug)]
pub(crate) struct Shared {
    thread: String,
    post: String,
    made_in: Option<String>,
}

impl FixtureBoard {
    /// Deleted (`Board::delete_file`): gone at once from the files, the Mac's folder and posts, then core.
    pub(crate) fn write_delete_file(&mut self, file: &str) -> Result<(), String> {
        if !self.files.has(file) {
            return Err(NOT_ON_BOARD.into());
        }
        let removed = self.files.remove(file);
        let mut posts = vec![];
        let mut strip = |list: &mut Vec<Post>| {
            for p in list.iter_mut() {
                if let Some(made) = without_file(p, file) {
                    posts.push((p.clone(), made.clone()));
                    *p = made;
                }
            }
        };
        for (_, list) in self.posts.iter_mut() {
            if list.iter().any(|p| without_file(p, file).is_some()) {
                strip(std::sync::Arc::make_mut(list));
            }
        }
        for (_, _, list) in self.sides.iter_mut() {
            strip(list);
        }
        self.changes += 1;
        let back = Back::File(Box::new(Deleted { file: file.to_string(), removed, posts }));
        self.answer(format!("DeleteFile {file}"), Some(back), DELETE_REFUSED);
        Ok(())
    }

    /// A deletion core turned down, put back: the file as it was, and each post that showed it, unless it's been
    /// changed since. True: put back.
    pub(crate) fn put_back_file(&mut self, d: Deleted) -> bool {
        if self.files.has(&d.file) {
            return false;
        }
        self.files.restore(&d.file, d.removed);
        for (was, made) in d.posts {
            let main = self.posts.iter_mut().find_map(|(_, l)| l.iter().position(|p| *p == made).map(|i| (l, i)));
            if let Some((list, i)) = main {
                std::sync::Arc::make_mut(list)[i] = was;
            } else if let Some(p) = self.sides.iter_mut().flat_map(|(_, _, l)| l.iter_mut()).find(|p| **p == made) {
                *p = was;
            }
        }
        self.changes += 1;
        true
    }

    /// Shared (`Board::share_file`): the post in its thread at once (a new thread first in its channel), then core.
    pub(crate) fn write_share_file(
        &mut self,
        file: &str,
        version: Option<&str>,
        to: ShareTo,
        text: &str,
    ) -> Result<(), String> {
        let Some(f) = self.files.file(file) else { return Err(NOT_ON_BOARD.into()) };
        if let Some(v) = version
            && !f.versions.iter().any(|x| x.id == v)
        {
            return Err("That version isn't on the board".into());
        }
        let text = text.trim();
        let mut blocks = share_blocks(text, file, version);
        self.next_post += 1;
        let n = self.next_post;
        for (i, b) in blocks.as_array_mut().into_iter().flatten().enumerate() {
            b["id"] = json!(format!("block_{n}_{i}"));
        }
        let now = iso(unix_now());
        let me = self.me();
        let post_of = |thread: &str| -> Post {
            from(json!({"id": format!("post_{n}"), "thread": {"id": thread}, "author": {"id": "mem_2", "name": me},
                        "createdAt": now, "blocks": blocks}))
        };
        let (act, shared) = match to {
            ShareTo::Thread(thread) => {
                let Some((_, t)) = self.threads.iter_mut().find(|(_, t)| t.id == thread) else {
                    return Err("That thread isn't on this board".into());
                };
                t.replies += 1;
                let post = post_of(&thread);
                match self.posts.iter_mut().find(|(t, _)| *t == thread) {
                    Some((_, list)) => std::sync::Arc::make_mut(list).push(post),
                    None => self.posts.push((thread.clone(), std::sync::Arc::new(vec![post]))),
                }
                (format!("CreatePost {thread} {file}"), Shared { thread, post: format!("post_{n}"), made_in: None })
            }
            ShareTo::NewThread { channel, title } => {
                let title = title.trim();
                if title.is_empty() {
                    return Err("Give the new thread a title".into());
                }
                let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) else {
                    return Err("That channel isn't on this board".into());
                };
                c.thread_count += 1;
                let id = format!("thr_{}", 40_000 + self.made_id());
                let preview: String = text.chars().take(90).collect();
                let thread: Thread = from(json!({"id": id, "channel": {"id": channel}, "title": title,
                    "startedBy": {"id": "mem_2", "name": me}, "createdAt": now, "replies": 0,
                    "preview": if preview.is_empty() { None } else { Some(preview) }, "lastPostAt": now}));
                self.threads.insert(0, (channel.clone(), thread));
                self.posts.push((id.clone(), std::sync::Arc::new(vec![post_of(&id)])));
                (
                    format!("CreateThread {channel} {file}"),
                    Shared { thread: id, post: format!("post_{n}"), made_in: Some(channel) },
                )
            }
        };
        self.changes += 1;
        self.answer(act, Some(Back::Share(shared)), SHARE_REFUSED);
        Ok(())
    }

    /// A machine asked for work (`Board::create_request`): core told, nothing shown; a refusal's line all the same.
    pub(crate) fn write_create_request(&mut self, kind: &str, params: Value) -> Result<(), String> {
        if kind.is_empty() {
            return Err("Say what to ask the Mac for".into());
        }
        self.answer(format!("CreateJob {kind} {params}"), Some(Back::Request), REQUEST_REFUSED);
        Ok(())
    }

    /// A share core turned down, taken back: its post, and the thread it made unless someone's posted in it since.
    /// True: something went.
    pub(crate) fn take_back_share(&mut self, s: Shared) -> bool {
        let Some(at) = self.posts.iter().position(|(t, _)| *t == s.thread) else { return false };
        let list = std::sync::Arc::make_mut(&mut self.posts[at].1);
        let before = list.len();
        list.retain(|p| p.id != s.post);
        if list.len() == before {
            return false;
        }
        match s.made_in {
            Some(channel) if list.is_empty() => {
                self.posts.remove(at);
                self.threads.retain(|(_, t)| t.id != s.thread);
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == channel) {
                    c.thread_count = (c.thread_count - 1).max(0);
                }
            }
            _ => {
                if let Some((_, t)) = self.threads.iter_mut().find(|(_, t)| t.id == s.thread) {
                    t.replies = (t.replies - 1).max(0);
                }
            }
        }
        self.changes += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(b: &FixtureBoard, thread: &str) -> Vec<String> {
        b.thread_files(thread).thread_files.iter().filter_map(|f| f.file.as_option().map(|r| r.id.clone())).collect()
    }

    fn shows(p: &Post, file: &str) -> bool {
        p.blocks.iter().any(|b| matches!(&b.family, Some(F::Files(f)) if f.files.iter().any(|x| x.file.as_option().is_some_and(|r| r.id == file))))
    }

    fn posts_showing(b: &FixtureBoard, file: &str) -> usize {
        b.posts.iter().flat_map(|(_, l)| l.iter()).filter(|p| shows(p, file)).count()
    }

    #[test]
    fn the_blocks_are_the_words_then_the_file_at_its_version() {
        assert_eq!(
            share_blocks("Look at the halo", "file_9001", Some("ver_9102")),
            json!([{"text": {"markdown": "Look at the halo"}}, {"files": {"files": [{"file": {"id": "file_9001"}, "version": {"id": "ver_9102"}}]}}])
        );
        assert_eq!(
            share_blocks("", "file_9001", None),
            json!([{"files": {"files": [{"file": {"id": "file_9001"}}]}}]),
            "no words: the file alone"
        );
    }

    #[test]
    fn a_deletion_shows_at_once_everywhere_the_file_was_and_core_hears_it() {
        let mut b = FixtureBoard::new();
        assert!(ids(&b, "thr_30002").contains(&"file_9001".to_string()));
        assert_eq!(posts_showing(&b, "file_9001"), 3, "two in Spike results, one in Every block");
        assert!(b.folder("renders/").unwrap().entries[0].file.is_set(), "the Mac's folder says it's on the board");
        let before = b.version();
        b.delete_file("file_9001").unwrap();
        assert!(b.version() > before, "the screens draw it again");
        assert!(!ids(&b, "thr_30002").contains(&"file_9001".to_string()), "gone from the thread's files");
        assert_eq!(ids(&b, "thr_30002"), ["file_9002", "file_9003", "file_9004"]);
        assert!(
            b.file("file_9001").is_none() && b.notes("file_9001").is_empty() && b.file_posts("file_9001").is_empty()
        );
        assert_eq!(posts_showing(&b, "file_9001"), 0, "gone from posts' files");
        let renders = b.folder("renders/").unwrap();
        assert!(!renders.entries[0].file.is_set(), "the Mac's file stays, no longer on the board");
        assert_eq!(renders.entries[0].name, "render.jpg");
        assert_eq!(b.acts(), ["DeleteFile file_9001"]);
        assert!(b.take_refused().is_empty(), "core took it");
        // again: it isn't there to delete
        assert_eq!(b.delete_file("file_9001"), Err(NOT_ON_BOARD.into()));
        assert_eq!(b.acts().len(), 1);
    }

    #[test]
    fn a_deletion_core_turns_down_is_put_back_as_it_was() {
        let mut b = FixtureBoard::new();
        let threads: Vec<(String, Vec<Post>)> = b.posts.iter().map(|(t, l)| (t.clone(), l.to_vec())).collect();
        let (files, notes, folder) = (ids(&b, "thr_30002"), b.notes("file_9001"), b.folder("renders/"));
        b.refuse_writes(Some("only its uploader or an admin can delete it"));
        b.delete_file("file_9001").unwrap();
        assert!(b.file("file_9001").is_none(), "gone at once, before core's answer");
        assert_eq!(b.take_refused(), ["Couldn't delete it: only its uploader or an admin can delete it"]);
        assert_eq!(ids(&b, "thr_30002"), files, "back in the list, in its places");
        assert_eq!(b.notes("file_9001"), notes, "its notes too");
        assert_eq!(b.folder("renders/"), folder);
        let now: Vec<(String, Vec<Post>)> = b.posts.iter().map(|(t, l)| (t.clone(), l.to_vec())).collect();
        assert_eq!(now, threads, "every post as it was");
        assert!(b.take_refused().is_empty(), "said once");
    }

    #[test]
    fn a_real_threads_file_goes_from_its_post_and_comes_back() {
        let mut b = FixtureBoard::new();
        let real = ids(&b, "thr_17421")[0].clone();
        assert_eq!(posts_showing(&b, &real), 1);
        b.refuse_writes(Some("offline"));
        b.delete_file(&real).unwrap();
        assert!(ids(&b, "thr_17421").iter().all(|f| *f != real) && posts_showing(&b, &real) == 0);
        assert_eq!(b.take_refused().len(), 1);
        assert_eq!(posts_showing(&b, &real), 1, "back on its post");
        assert!(b.file(&real).is_some());
    }

    #[test]
    fn a_share_to_a_thread_shows_there_at_once_with_the_words_and_the_file() {
        let mut b = FixtureBoard::new();
        let before = b.posts("thr_28818").len();
        let replies = b.threads.iter().find(|(_, t)| t.id == "thr_28818").unwrap().1.replies;
        b.share_file("file_9001", Some("ver_9101"), ShareTo::Thread("thr_28818".into()), "  The first cut  ").unwrap();
        let posts = b.posts("thr_28818");
        assert_eq!(posts.len(), before + 1, "at the thread's end at once");
        let p = posts.last().unwrap();
        assert_eq!(crate::post_text(p), "The first cut\n[image]", "the words, trimmed, then the file");
        assert!(shows(p, "file_9001"));
        let Some(F::Files(f)) = &p.blocks[1].family else { panic!("the file after the words") };
        assert_eq!(f.files[0].version.as_option().map(|v| v.id.as_str()), Some("ver_9101"), "at the version open");
        assert_eq!(b.threads.iter().find(|(_, t)| t.id == "thr_28818").unwrap().1.replies, replies + 1);
        assert!(ids(&b, "thr_28818").contains(&"file_9001".to_string()), "in the thread's files");
        assert_eq!(b.acts(), ["CreatePost thr_28818 file_9001"]);
        assert!(b.take_refused().is_empty());
        // something wrong: refused at once, nothing asked
        assert_eq!(b.share_file("file_1", None, ShareTo::Thread("thr_28818".into()), ""), Err(NOT_ON_BOARD.into()));
        assert!(b.share_file("file_9001", None, ShareTo::Thread("thr_nope".into()), "").is_err());
        assert!(b.share_file("file_9001", Some("ver_1"), ShareTo::Thread("thr_28818".into()), "").is_err());
        assert_eq!(b.acts().len(), 1);
    }

    #[test]
    fn a_share_to_a_new_thread_makes_it_first_in_its_channel_with_the_file_in_its_first_post() {
        let mut b = FixtureBoard::new();
        let channel = b.threads("ch_2")[0].channel.as_option().unwrap().id.clone();
        let count = b.channels().into_iter().find(|c| c.id == channel).unwrap().thread_count;
        b.share_file(
            "file_9002",
            None,
            ShareTo::NewThread { channel: channel.clone(), title: " Demo cut ".into() },
            "",
        )
        .unwrap();
        let t = b.threads(&channel)[0].clone();
        assert_eq!(t.title, "Demo cut");
        let posts = b.posts(&t.id);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].blocks.len(), 1, "no words: the file alone");
        assert!(shows(&posts[0], "file_9002"));
        assert_eq!(b.channels().into_iter().find(|c| c.id == channel).unwrap().thread_count, count + 1);
        assert_eq!(b.acts(), [format!("CreateThread {channel} file_9002")]);
        assert_eq!(
            b.share_file("file_9002", None, ShareTo::NewThread { channel: channel.clone(), title: "  ".into() }, ""),
            Err("Give the new thread a title".into())
        );
        assert!(
            b.share_file("file_9002", None, ShareTo::NewThread { channel: "ch_nope".into(), title: "A".into() }, "")
                .is_err()
        );
    }

    #[test]
    fn a_share_core_turns_down_is_taken_back_saying_why() {
        let mut b = FixtureBoard::new();
        let before = b.posts("thr_28818");
        b.refuse_writes(Some("you can't post in that thread"));
        b.share_file("file_9001", None, ShareTo::Thread("thr_28818".into()), "Look").unwrap();
        assert_eq!(b.posts("thr_28818").len(), before.len() + 1, "shown at once");
        assert_eq!(b.take_refused(), ["Couldn't share it: you can't post in that thread"]);
        assert_eq!(b.posts("thr_28818"), before, "taken back");
        // a new thread: it goes too
        let channel = b.threads("ch_2")[0].channel.as_option().unwrap().id.clone();
        let threads = b.threads(&channel);
        b.share_file("file_9001", None, ShareTo::NewThread { channel: channel.clone(), title: "Hero".into() }, "")
            .unwrap();
        assert_eq!(b.threads(&channel).len(), threads.len() + 1);
        assert_eq!(b.take_refused(), ["Couldn't share it: you can't post in that thread"]);
        assert_eq!(b.threads(&channel), threads, "the thread it made, gone");
    }

    #[test]
    fn a_request_is_createjob_with_its_kinds_own_params_or_an_extensions() {
        assert_eq!(
            job("publish", json!({"path": "renders/render.jpg"})),
            json!({"kind": "publish", "params": {"publish": {"path": "renders/render.jpg"}}})
        );
        assert_eq!(
            job("resolve_render", json!({"timeline": "Edit 3"})),
            json!({"kind": "resolve_render", "params": {"extension": {"timeline": "Edit 3"}}}),
            "an extension's command: free-form under extension"
        );
    }

    #[test]
    fn a_request_goes_to_core_and_a_refusal_says_so_with_nothing_to_put_back() {
        let mut b = FixtureBoard::new();
        let before = b.version();
        b.create_request("publish", json!({"path": "renders/render.jpg"})).unwrap();
        b.create_request("resolve_render", json!({"timeline": "Edit 3"})).unwrap();
        assert_eq!(
            b.acts(),
            [r#"CreateJob publish {"path":"renders/render.jpg"}"#, r#"CreateJob resolve_render {"timeline":"Edit 3"}"#]
        );
        assert_eq!(b.version(), before, "nothing shows for it");
        assert!(b.take_refused().is_empty());
        b.refuse_writes(Some("no machine can publish"));
        b.create_request("publish", json!({"path": "renders/render.jpg"})).unwrap();
        assert_eq!(b.take_refused(), ["Couldn't ask the Mac: no machine can publish"]);
        assert!(b.take_refused().is_empty(), "said once");
        assert_eq!(b.create_request("", json!({})), Err("Say what to ask the Mac for".into()));
        assert_eq!(b.acts().len(), 3);
    }

    #[test]
    fn a_files_address_is_on_the_boards_unless_its_whole() {
        assert_eq!(absolute("https://pointman.ai", "/media/6ca5").as_deref(), Some("https://pointman.ai/media/6ca5"));
        assert_eq!(absolute("https://pointman.ai/", "/media/6ca5").as_deref(), Some("https://pointman.ai/media/6ca5"));
        assert_eq!(
            absolute("https://core.example:8443/api", "/pages/1/index.html").as_deref(),
            Some("https://core.example:8443/pages/1/index.html"),
            "a path from the root: on the scheme and host"
        );
        assert_eq!(absolute("http://127.0.0.1:9", "media/x").as_deref(), Some("http://127.0.0.1:9/media/x"));
        assert_eq!(
            absolute("https://pointman.ai", "https://bucket.example/x.mp4?sig=1").as_deref(),
            Some("https://bucket.example/x.mp4?sig=1"),
            "a whole address as it is"
        );
        assert_eq!(absolute("", "/media/6ca5"), None, "no address to put it on");
        assert_eq!(absolute("https://pointman.ai", ""), None);
        let b = FixtureBoard::new();
        assert_eq!(b.web_url("/media/6ca5").as_deref(), Some("https://pointman.ai/media/6ca5"), "the fixture's board");
    }

    #[test]
    fn a_board_without_these_writes_says_so() {
        use crate::writes::CANT;
        struct Bare;
        impl Board for Bare {
            fn me(&self) -> String {
                String::new()
            }
            fn counts(&self) -> crate::Counts {
                Default::default()
            }
            fn projects(&self) -> Vec<crate::Project> {
                vec![]
            }
            fn channels(&self) -> Vec<crate::Channel> {
                vec![]
            }
            fn groups(&self) -> Vec<crate::Group> {
                vec![]
            }
            fn threads(&self, _: &str) -> Vec<Thread> {
                vec![]
            }
            fn inbox(&self) -> Vec<Thread> {
                vec![]
            }
            fn needs_you(&self) -> Vec<Thread> {
                vec![]
            }
            fn tasks(&self, _: &str) -> Vec<crate::Task> {
                vec![]
            }
            fn panes(&self) -> Vec<crate::Pane> {
                vec![]
            }
            fn posts(&self, _: &str) -> Vec<Post> {
                vec![]
            }
            fn reply(&mut self, _: &str, _: &str) -> Option<Post> {
                None
            }
            fn read(&mut self, _: &str) {}
        }
        let mut b = Bare;
        assert_eq!(b.delete_file("file_1"), Err(CANT.into()));
        assert_eq!(b.share_file("file_1", None, ShareTo::Thread("thr_1".into()), ""), Err(CANT.into()));
        assert_eq!(b.create_request("publish", json!({"path": "a.png"})), Err(CANT.into()));
        assert_eq!(b.web_url("/media/1"), None, "no address");
        assert_eq!(b.web_url("https://x.example/a").as_deref(), Some("https://x.example/a"));
    }
}
