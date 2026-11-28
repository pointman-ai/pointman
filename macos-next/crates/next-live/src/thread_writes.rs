//! The open channel's Rename…, Archive and Unarchive, Stop Auto-Sync and Stop the Agent on core (VEL-104), as the Swift app
//! sends them: UpdateChannel {channel, name}, ArchiveChannel or RestoreChannel {channel}, DeleteSync {sync} (ThreadView.swift's `stopSync`), and StopRun {run} on the run that
//! GetChannel {include_runs} says is running (`stop`, Swift's `runs.first { $0.status == "running" }`).
//!
//! A change to a thread shows here at once, in every copy kept (your list, one asked for alone), then
//! goes on the writer (writes.rs) in order. One core turns down is put back, unless it's been changed again since, and
//! its line waits for the app ("Couldn't archive it: …", core's words). Core's answer to a rename or an archive is the
//! thread as core has it: its title and its archive, kept in place of ours.
//!
//! A Needs you record's Mark Complete or Dismiss takes it off at once, then AcknowledgeNeedRecord (a done one) or
//! DismissNeedRecord {record, version}; back where it was if core turns it down. Open the Mention asks core for the
//! channel's oldest unread mention of you (ListUnreadMentions {channel}) on the writer, after the writes before
//! it; what it comes to waits for the app (`take_mention`).

use std::collections::HashMap;
use std::sync::Arc;

use next_board::thread_writes::{self as tw, NO_AGENT, STOP_REFUSED};
use next_board::{Thread, pb};
use pointman_client::Client;
use serde_json::{Value, json};

use crate::writes::{Job, Work, send, send_work, words};
use crate::{Shared, State, call, find};

/// What's kept here for the app.
#[derive(Default)]
pub(crate) struct Kept {
    /// a thread's next mention, as a find came to it, until the app takes it
    pub(crate) found: HashMap<String, tw::Found>,
    /// a channel's badge's posts, as a find came to them, until the app takes them (VEL-200)
    pub(crate) alerts: HashMap<String, tw::Alerts>,
}

/// Each copy of a thread kept here; whether there was one.
fn each(st: &mut State, thread: &str, mut f: impl FnMut(&mut Thread)) -> bool {
    let mut any = false;
    for t in st.channels.iter_mut().filter(|t| t.id == thread) {
        f(t);
        any = true;
    }
    if let Some(t) = st.extra.get_mut(thread) {
        f(t);
        any = true;
    }
    any
}

/// What core's answer says of the thread: its title and its archive, over ours (its other fields are as it has them
/// for whoever asked, unread and all, which a list keeps from its own load).
fn took_thread(st: &mut State, thread: &str, v: Value) {
    let Some(core) = v.get("channel").cloned().and_then(|t| serde_json::from_value::<Thread>(t).ok()) else { return };
    if core.id != thread {
        return;
    }
    each(st, thread, |t| {
        if core.name.as_deref().is_some_and(|n| !n.is_empty()) {
            t.name = core.name.clone();
        }
        t.archived_at = core.archived_at.clone();
        t.archived_by = core.archived_by.clone();
    });
}

/// One change to a thread: here at once (`change`), then `method` with `req` on the writer; put back as it was if core
/// turns it down (unless changed since), saying `line`; core's thread in its place when it takes it.
fn change(
    shared: &Arc<Shared>,
    client: &Client,
    thread: &str,
    method: &'static str,
    req: Value,
    line: &'static str,
    change: impl Fn(&mut Thread),
) -> Result<(), String> {
    let (was, made) = {
        let mut st = shared.state.lock().unwrap();
        let was = find(&st, thread).cloned().ok_or("That channel isn't loaded here")?;
        each(&mut st, thread, &change);
        let made = find(&st, thread).cloned().unwrap_or_else(|| was.clone());
        (was, made)
    };
    shared.changed();
    let (id, id2) = (thread.to_string(), thread.to_string());
    send(shared, client, Job {
        method,
        req,
        late: None,
        // as it was, where it still shows this change (not where a later one, or core's list read again since, took
        // its place); the refusal is said either way
        back: Box::new(move |st, e| {
            each(st, &id, |t| {
                if *t == made {
                    *t = was.clone();
                }
            });
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(move |st, v| took_thread(st, &id2, v)),
    });
    Ok(())
}

/// Its new title, at once, then UpdateChannel. Whoever made it, an owner or an admin, while it's open and not a DM.
pub(crate) fn rename(shared: &Arc<Shared>, client: &Client, thread: &str, title: &str) -> Result<(), String> {
    let title = tw::title_of(title)?;
    {
        let st = shared.state.lock().unwrap();
        let t = find(&st, thread).ok_or("That channel isn't loaded here")?;
        tw::can_rename(t, tw::started_by(t, &st.me, Some(st.me_id.as_str())) || st.owns_workspace == Some(true), &st.me)?;
        if t.name.as_deref() == Some(title.as_str()) {
            return Ok(());
        }
    }
    let req = tw::rename_request(thread, &title);
    change(shared, client, thread, "UpdateChannel", req, tw::RENAME_REFUSED, move |t| t.name = Some(title.clone()))
}

/// Archived by you at once (or open again), then ArchiveChannel or RestoreChannel.
pub(crate) fn archive(shared: &Arc<Shared>, client: &Client, thread: &str, archive: bool) -> Result<(), String> {
    let me = {
        let st = shared.state.lock().unwrap();
        let t = find(&st, thread).ok_or("That channel isn't loaded here")?;
        if tw::archived(t) == archive {
            return Ok(());
        }
        pb::MemberRef { id: st.me_id.clone(), name: st.me.clone(), ..Default::default() }
    };
    let now = next_board::unix_now();
    let line = if archive { tw::ARCHIVE_REFUSED } else { tw::UNARCHIVE_REFUSED };
    change(shared, client, thread, tw::archive_method(archive), tw::archive_request(thread), line, move |t| {
        if archive {
            t.archived_at = buffa_types::google::protobuf::Timestamp { seconds: now, ..Default::default() }.into();
            t.archived_by = me.clone().into();
        } else {
            t.archived_at = Default::default();
            t.archived_by = Default::default();
        }
    })
}

/// Its folder line gone at once, then DeleteSync on its sync.
pub(crate) fn stop_sync(shared: &Arc<Shared>, client: &Client, thread: &str) -> Result<(), String> {
    let sync = {
        let st = shared.state.lock().unwrap();
        let t = find(&st, thread).ok_or("That channel isn't loaded here")?;
        t.sync.as_option().and_then(|s| s.id.clone()).filter(|s| !s.is_empty()).ok_or(tw::NO_SYNC)?
    };
    change(shared, client, thread, "DeleteSync", tw::sync_request(&sync), tw::SYNC_REFUSED, |t| t.sync = Default::default())
}

/// The run at work in it, as core says now (GetChannel {include_runs}), stopped (StopRun); none running: NO_AGENT, as
/// a line for the app.
pub(crate) fn stop_agent(shared: &Arc<Shared>, client: &Client, thread: &str) -> Result<(), String> {
    let id = thread.to_string();
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let got: pb::GetChannelResponse = call(c, "GetChannel", json!({"channel": {"id": id}, "includeRuns": true}))?;
            let running = got.runs.iter().find(|r| r.state == pb::run::State::STATE_RUNNING).map(|r| r.id.clone());
            let Some(run) = running else { return Err(NO_AGENT.into()) };
            call::<Value>(c, "StopRun", tw::stop_request(&run))
        }),
        back: Box::new(|_, e| Some(if e == NO_AGENT { NO_AGENT.to_string() } else { format!("{STOP_REFUSED}: {}", words(e)) })),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// A record off Needs you at once, then AcknowledgeNeedRecord or DismissNeedRecord at the version shown; one core turns
/// down is back where it was (one core says isn't there is off all the same).
pub(crate) fn clear_record(shared: &Arc<Shared>, client: &Client, record: &str, version: i64, done: bool) -> Result<(), String> {
    let (at, was) = {
        let mut st = shared.state.lock().unwrap();
        let Some(list) = st.attention.records.as_mut() else { return Err("Needs you isn't loaded yet".into()) };
        let Some(at) = list.iter().position(|r| r.id == record) else { return Ok(()) };
        (at, list.remove(at))
    };
    shared.changed();
    let line = if done { tw::COMPLETE_REFUSED } else { tw::DISMISS_REFUSED };
    send(shared, client, Job {
        method: tw::record_method(done),
        req: tw::record_request(record, version),
        late: None,
        back: Box::new(move |st, e| {
            if crate::writes::not_found(e) {
                return None;
            }
            // back where it was, unless core's list read again since has it already; the refusal is said either way
            let list = st.attention.records.get_or_insert_with(Vec::new);
            if !list.iter().any(|r| r.id == was.id) {
                let at = at.min(list.len());
                list.insert(at, was);
            }
            Some(format!("{line}: {}", words(e)))
        }),
        took: Box::new(|_, _| {}),
    });
    Ok(())
}

/// Asks core for the channel's oldest unread mention of you; what it comes to waits in `Kept::found`.
pub(crate) fn find_mention(shared: &Arc<Shared>, client: &Client, channel: &str) {
    shared.state.lock().unwrap().lists.found.remove(channel);
    let (ch, back_th, took_th) = (channel.to_string(), channel.to_string(), channel.to_string());
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| call::<Value>(c, "ListUnreadMentions", tw::mentions_request(&ch))),
        back: Box::new(move |st, e| {
            st.lists.found.insert(back_th, Err(format!("{}: {}", tw::MENTION_REFUSED, words(e))));
            None
        }),
        took: Box::new(move |st, v| {
            st.lists.found.insert(took_th, Ok(tw::first_mention(&v)));
        }),
    });
}

/// Asks core for the posts behind a channel's badge (VEL-200): its unread mentions of you (each read for its author
/// and words, at once), else its newest posts by others, as many as it has new; what they come to waits in
/// `Kept::alerts`.
pub(crate) fn find_alerts(shared: &Arc<Shared>, client: &Client, channel: &str, mentions: bool) {
    let (unread, me) = {
        let mut st = shared.state.lock().unwrap();
        st.lists.alerts.remove(channel);
        let unread = st.channels.iter().chain(st.extra.values()).find(|c| c.id == channel).map_or(0, |c| c.unread.max(0) as usize);
        (unread, st.me_id.clone())
    };
    let most = tw::ALERT_ROWS + 1;
    let (ch, back_ch, took_ch) = (channel.to_string(), channel.to_string(), channel.to_string());
    send_work(shared, client, Work::Run {
        run: Box::new(move |_, c| {
            let posts: Vec<pb::Post> = if mentions {
                // core's are oldest first: every page to the last, keeping only the newest `most` (sheepgpt [80580],
                // [80588]: a cap on pages left the newest out); a cursor core gives twice ends it
                let mut kept: std::collections::VecDeque<String> = std::collections::VecDeque::with_capacity(most + 1);
                let mut after: Option<String> = None;
                loop {
                    let mut page = json!({"limit": 200});
                    if let Some(a) = &after {
                        page["after"] = json!(a);
                    }
                    let got: Value = call(c, "ListUnreadMentions", json!({"channel": {"id": ch}, "page": page}))?;
                    for id in got.get("unreadMentions").and_then(Value::as_array).into_iter().flatten()
                        .filter_map(|m| m.pointer("/post/id").and_then(Value::as_str))
                    {
                        kept.push_back(id.to_string());
                        if kept.len() > most {
                            kept.pop_front();
                        }
                    }
                    let next = got.pointer("/page/next").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
                    if next.is_none() || next == after {
                        break;
                    }
                    after = next;
                }
                let ids: Vec<String> = kept.into_iter().rev().collect();
                std::thread::scope(|s| {
                    let reads: Vec<_> = ids.iter().map(|id| {
                        let c = c.clone();
                        s.spawn(move || call::<pb::GetPostResponse>(&c, "GetPost", json!({"post": {"id": id}})))
                    }).collect();
                    reads.into_iter().filter_map(|r| r.join().ok()?.ok()?.post.into_option()).collect()
                })
            } else {
                // a page of 200 (core's most): your own posts between them don't leave it short (sheepgpt [80580])
                let got: pb::ListPostsResponse = call(c, "ListPosts", json!({"channel": {"id": ch}, "order": "ORDER_NEWEST", "page": {"limit": 200}}))?;
                got.posts.into_iter().filter(|p| p.author.as_option().is_none_or(|a| a.id != me)).take(unread.min(most)).collect()
            };
            Ok(Value::Array(posts.iter().map(tw::alert_of).map(|a| json!({"post": a.post, "author": a.author, "words": a.words})).collect()))
        }),
        back: Box::new(move |st, e| {
            st.lists.alerts.insert(back_ch, Err(format!("{}: {}", tw::ALERTS_REFUSED, words(e))));
            None
        }),
        took: Box::new(move |st, v| {
            let field = |a: &Value, k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let found = v.as_array().into_iter().flatten().map(|a| tw::Alert { post: field(a, "post"), author: field(a, "author"), words: field(a, "words") }).collect();
            st.lists.alerts.insert(took_ch, Ok(found));
        }),
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use next_board::Board;
    use serde_json::{Value, json};

    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    type Sent = Arc<Mutex<Vec<(String, String, Value)>>>;

    /// A stand-in core with one channel and one thread of yours in it, auto-synced, that notes every write (method,
    /// path, body) and turns down those whose body has `refuse` in it.
    fn core(refuse: &'static str, runs: Value) -> (String, Sent) {
        let (url, sent, _) = core_counted(refuse, runs);
        (url, sent)
    }

    /// `core`, with how often the board has listed its threads. It keeps the thread as a real core does: a new title,
    /// archived or not, and its sync gone are in its next list (the board lists them again whenever its stream
    /// breaks, and this one has no stream, so it breaks often).
    fn core_counted(refuse: &'static str, runs: Value) -> (String, Sent, Arc<AtomicUsize>) {
        let sent: Sent = Arc::default();
        let seen = sent.clone();
        let listed = Arc::new(AtomicUsize::new(0));
        let lists = listed.clone();
        let kept = Mutex::new(json!({"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Release", "joined": true,
            "createdBy": {"id": "mem_1", "name": "james"}, "sync": {"id": "sync_4", "path": "renders/today"}}));
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => {
                    lists.fetch_add(1, Ordering::SeqCst);
                    (200, json!({"channels": [kept.lock().unwrap().clone()]}))
                }
                ("GET", r) if r.ends_with("/channels/ch_3") => (200, json!({"channel": {"id": "ch_3"}, "runs": runs.clone()})),
                ("GET", r) if r.contains("/mentions") => (200, json!({"unreadMentions": [{"post": {"id": "post_7"}, "channel": {"id": "ch_3"}}]})),
                ("GET", r) if r.ends_with("/needRecords") => (200, json!({"needRecords": [
                    {"id": "mac-m4/sessions/scene/perm", "state": "STATE_BLOCKED", "kind": "KIND_PERMISSION", "alert": true, "version": 2},
                    {"id": "mac-m4/builds/next", "state": "STATE_DONE", "kind": "KIND_BUILD", "version": 5}]})),
                ("GET", _) => (200, json!({})),
                (m, p) => {
                    let refused = !refuse.is_empty() && body.to_string().contains(refuse);
                    // (kept before it's noted: a test that sees the write noted sees core's list with it)
                    if !refused {
                        let mut t = kept.lock().unwrap();
                        let t = t.as_object_mut().unwrap();
                        let low = p.to_lowercase();
                        if m == "DELETE" && p.contains("sync_4") {
                            t.remove("sync");
                        } else if low.contains("restore") || low.contains("unarchive") {
                            t.remove("archivedAt");
                            t.remove("archivedBy");
                        } else if low.contains("archive") {
                            t.insert("archivedAt".into(), json!("2026-11-12T04:00:00Z"));
                            t.insert("archivedBy".into(), json!({"id": "mem_1", "name": "james"}));
                        } else if let (true, Some(name)) = (p.contains("ch_3"), body.get("name").and_then(Value::as_str)) {
                            t.insert("name".into(), json!(name.trim()));
                        }
                    }
                    seen.lock().unwrap().push((m.to_string(), p.to_string(), body.clone()));
                    if refused {
                        return (500, json!({"error": {"message": "core is down"}}));
                    }
                    if p.contains("archive") {
                        return (200, json!({"channel": {"id": "ch_3", "name": "Release", "archivedAt": "2026-11-12T04:00:00Z",
                            "archivedBy": {"id": "mem_1", "name": "james"}}}));
                    }
                    (200, json!({}))
                }
            }
        });
        (url, sent, listed)
    }

    fn open(url: &str) -> LiveBoard {
        let b = LiveBoard::open(url, "tok");
        wait_for("the channel", || b.channels().len() == 1);
        // (who you are comes in its own read, which may be later)
        wait_for("you", || !b.shared.state.lock().unwrap().me_id.is_empty());
        b
    }

    fn thread(b: &LiveBoard) -> next_board::Thread {
        b.thread_info("ch_3").expect("loaded")
    }

    /// The board's threads listed again from core, twice: one loader reads them, one at a time, so the first list is
    /// in place once core is asked for the second.
    fn listed_again(b: &LiveBoard, listed: &AtomicUsize) {
        let n = listed.load(Ordering::SeqCst);
        b.shared.want(crate::Want::Lists);
        wait_for("the threads listed again", || listed.load(Ordering::SeqCst) > n);
        b.shared.want(crate::Want::Lists);
        wait_for("and again", || listed.load(Ordering::SeqCst) > n + 1);
    }

    #[test]
    fn rename_shows_at_once_then_tells_core() {
        let (url, sent) = core("", json!([]));
        let mut b = open(&url);
        assert!(b.started_it(&thread(&b)), "yours, by id");
        b.rename_thread("ch_3", " Release 51 ").unwrap();
        assert_eq!(thread(&b).name.as_deref(), Some("Release 51"));
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (_, path, body) = sent.lock().unwrap()[0].clone();
        assert!(path.contains("ch_3"), "{path}");
        assert!(body.to_string().contains("Release 51"), "{body}");
    }

    #[test]
    fn a_rename_core_turns_down_is_put_back_with_its_words() {
        let (url, _) = core("Gone wrong", json!([]));
        let mut b = open(&url);
        b.rename_thread("ch_3", "Gone wrong").unwrap();
        // (core's list may come again first, with the title it kept: the refusal is waited for, not the title)
        let mut said = vec![];
        wait_for("the refusal", || {
            said.extend(b.take_refused());
            !said.is_empty()
        });
        assert!(said.iter().any(|l| l == "Couldn't rename: core is down"), "{said:?}");
        assert_eq!(thread(&b).name.as_deref(), Some("Release"), "put back");
    }

    #[test]
    fn archive_marks_it_yours_at_once_and_keeps_cores_answer() {
        let (url, sent, listed) = core_counted("", json!([]));
        let mut b = open(&url);
        b.archive_thread("ch_3", true).unwrap();
        let t = thread(&b);
        assert!(next_board::thread_writes::archived(&t));
        assert_eq!(next_board::thread_writes::archived_line(&t, "james"), "Archived by you");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        assert!(sent.lock().unwrap()[0].1.contains("archive"), "ArchiveChannel: {:?}", sent.lock().unwrap()[0]);
        wait_for("core's time", || thread(&b).archived_at.as_option().is_some_and(|a| a.seconds > 0));
        // still archived as core lists it, and an archived thread keeps its title
        listed_again(&b, &listed);
        assert!(next_board::thread_writes::archived(&thread(&b)));
        assert!(b.rename_thread("ch_3", "x").is_err_and(|w| w.ends_with("unarchive it first")));
    }

    #[test]
    fn stop_auto_sync_takes_its_line_off_at_once_and_deletes_the_sync() {
        let (url, sent, listed) = core_counted("", json!([]));
        let mut b = open(&url);
        b.stop_sync("ch_3").unwrap();
        assert!(thread(&b).sync.as_option().is_none());
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (method, path, _) = sent.lock().unwrap()[0].clone();
        assert!(path.contains("sync_4"), "{method} {path}");
        // none from then on, as core has it (not straight away: a list core sent before it took the delete may come
        // in after the line went off, until the next)
        listed_again(&b, &listed);
        assert_eq!(b.stop_sync("ch_3"), Err(next_board::thread_writes::NO_SYNC.into()), "none now");
    }

    #[test]
    fn stop_the_agent_stops_the_running_run_and_none_says_so() {
        let (url, sent) = core("", json!([{"id": "run_8", "state": "STATE_DONE"}, {"id": "run_9", "state": "STATE_RUNNING"}]));
        let mut b = open(&url);
        b.stop_agent("ch_3").unwrap();
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        assert!(sent.lock().unwrap()[0].1.contains("run_9"), "{:?}", sent.lock().unwrap()[0]);
        let (url, sent) = core("", json!([{"id": "run_8", "state": "STATE_DONE"}]));
        let mut b = open(&url);
        b.stop_agent("ch_3").unwrap();
        wait_for("its line", || b.take_refused().iter().any(|l| l == next_board::thread_writes::NO_AGENT));
        assert!(sent.lock().unwrap().is_empty(), "nothing stopped");
    }

    #[test]
    fn a_record_leaves_needs_you_at_once_and_a_refusal_puts_it_back() {
        let (url, sent) = core("mac-m4/builds/next", json!([]));
        let mut b = open(&url);
        wait_for("the records", || b.need_records().is_some_and(|r| r.len() == 2));
        b.clear_record("mac-m4/sessions/scene/perm", 2, false).unwrap();
        assert_eq!(b.need_records().unwrap().len(), 1, "off at once");
        wait_for("core told", || !sent.lock().unwrap().is_empty());
        let (_, path, body) = sent.lock().unwrap()[0].clone();
        assert!(path.to_lowercase().contains("dismiss") && body.to_string().contains("scene/perm"), "{path} {body}");
        // core turns the done one's down: back where it was, saying so
        b.clear_record("mac-m4/builds/next", 5, true).unwrap();
        let mut said = vec![];
        wait_for("the refusal", || {
            said.extend(b.take_refused());
            !said.is_empty()
        });
        assert!(said.iter().any(|l| l == "It wasn't marked complete: core is down"), "{said:?}");
        assert!(b.need_records().is_some_and(|r| r.iter().any(|r| r.id == "mac-m4/builds/next")), "put back");
        assert!(sent.lock().unwrap()[1].1.to_lowercase().contains("acknowledge"), "{:?}", sent.lock().unwrap()[1]);
    }

    #[test]
    fn open_the_mention_finds_the_threads_oldest_unread_mention() {
        let (url, _) = core("", json!([]));
        let mut b = open(&url);
        assert_eq!(b.take_mention("ch_3"), None, "nothing asked");
        b.find_mention("ch_3");
        wait_for("its mention", || {
            let got = b.take_mention("ch_3");
            if got.is_some() {
                assert_eq!(got, Some(Ok(Some("post_7".to_string()))));
            }
            got.is_some()
        });
    }

    /// VEL-200: a thread read tells core even when it isn't among the threads loaded here (an older one, one opened from
    /// the Inbox), and the channel's @N is core's count after it, not a guess: a channel's own read leaves its threads'
    /// mentions unread, so its @N isn't zeroed here.
    #[test]
    fn reads_tell_core_and_take_its_count_after() {
        let sent: Sent = Arc::default();
        let seen = sent.clone();
        // @2 at first; core counts 1 once the thread's read
        let (url, _) = next_device::stand_in::core(move |method, path, body| {
            let path = path.split('?').next().unwrap().to_string();
            let read = seen.lock().unwrap().iter().any(|(_, p, _)| p.ends_with("/threads/post_9/readState"));
            let ch = |n: i32| json!({"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Planning", "joined": true, "unread": 1, "mentions": n});
            match (method, path.as_str()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [ch(2)]})),
                ("GET", r) if r.ends_with("/channels/ch_3") => (200, json!({"channel": ch(if read { 1 } else { 2 })})),
                ("GET", _) => (200, json!({})),
                (m, p) => {
                    seen.lock().unwrap().push((m.to_string(), p.to_string(), body.clone()));
                    (200, json!({}))
                }
            }
        });
        let mut b = open(&url);
        let at = |b: &LiveBoard| b.channel("ch_3").map(|c| c.mentions);
        assert_eq!(at(&b), Some(2));
        b.read("ch_3");
        wait_for("the channel's read told", || sent.lock().unwrap().iter().any(|(_, p, _)| p.ends_with("/channels/ch_3/readState")));
        assert_eq!(at(&b), Some(2), "its threads' mentions stay: core still counts them");
        // post_9's thread isn't in any list loaded here
        b.read_thread("ch_3", "post_9");
        wait_for("the thread's read told", || sent.lock().unwrap().iter().any(|(_, p, _)| p.ends_with("/threads/post_9/readState")));
        wait_for("core's count after it", || at(&b) == Some(1));
    }

    /// VEL-200 (sheepgpt [80580]): a badge's mentions are read to their last page, newest first, each with its author
    /// and words.
    #[test]
    fn a_badges_mentions_are_every_page_newest_first() {
        let (url, _) = next_device::stand_in::core(move |method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            let ch = json!({"id": "ch_3", "kind": "KIND_CHANNEL", "name": "Planning", "joined": true, "mentions": 12});
            let mention = |n: u32| json!({"post": {"id": format!("post_{n}")}, "channel": {"id": "ch_3"}});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [ch]})),
                // 12 over three pages, oldest first: the menu wants the newest 9, the last page's included
                ("GET", r) if r.ends_with("/mentions") && query.contains("cur_8") => (200, json!({"unreadMentions": (9..=12).map(mention).collect::<Vec<_>>()})),
                ("GET", r) if r.ends_with("/mentions") && query.contains("cur_4") => (200, json!({"unreadMentions": (5..=8).map(mention).collect::<Vec<_>>(), "page": {"next": "cur_8"}})),
                ("GET", r) if r.ends_with("/mentions") => (200, json!({"unreadMentions": (1..=4).map(mention).collect::<Vec<_>>(), "page": {"next": "cur_4"}})),
                ("GET", r) if r.contains("/posts/post_") => {
                    let id = r.rsplit('/').next().unwrap();
                    (200, json!({"post": {"id": id, "author": {"id": "mem_2", "name": "shipwright"},
                        "blocks": [{"text": {"markdown": format!("words of {id}")}}]}}))
                }
                _ => (200, json!({})),
            }
        });
        let mut b = open(&url);
        b.find_alerts("ch_3", true);
        let mut got = None;
        wait_for("the alerts", || {
            got = b.take_alerts("ch_3");
            got.is_some()
        });
        let got = got.unwrap().expect("found");
        let want: Vec<String> = (4..=12).rev().map(|n| format!("post_{n}")).collect();
        assert_eq!(got.iter().map(|a| a.post.clone()).collect::<Vec<_>>(), want, "every page, the newest 9, newest first");
        assert_eq!((got[0].author.as_str(), got[0].words.as_str()), ("shipwright", "words of post_12"));
    }

    #[test]
    fn a_scratch_board_withholds_them_outside_its_thread() {
        let (url, sent) = core("", json!([]));
        let mut b = open(&url).with_writes(pointman_client::Writes::Thread("ch_43983".into()));
        for got in [b.rename_thread("ch_3", "x"), b.archive_thread("ch_3", true), b.stop_sync("ch_3"), b.stop_agent("ch_3")] {
            assert!(got.as_ref().is_err_and(|w| w.contains("ch_43983")), "{got:?}");
        }
        assert_eq!(thread(&b).name.as_deref(), Some("Release"), "nothing changed");
        std::thread::sleep(Duration::from_millis(200));
        assert!(sent.lock().unwrap().is_empty(), "nothing sent");
    }
}
