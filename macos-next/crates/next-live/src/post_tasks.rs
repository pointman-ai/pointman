//! Link to Task… on core (VEL-101), as LinkTask.swift does it:
//!   - `suggest_of`: SuggestTasks {post, limit: 8}, read when the picker first asks for a post; kept, and read again
//!     after a link or unlink of it changes what core would leave out
//!   - `link`: LinkPost or UnlinkPost {post, task} on the writer; the chip comes with core's answer (its post's tasks,
//!     put in place of the ones shown, the rest of the post as it's shown here), a refusal says so in Swift's words
//!     ("Couldn't link to VEL-12: …") in `take_refused`

use std::sync::Arc;

use next_board::{pb, post_tasks};
use pointman_client::Client;

use crate::posts::{find, show};
use crate::writes::{Job, send, words};
use crate::{Shared, Want, call};

pub(crate) fn suggest_of(shared: &Shared, client: &Client, post: &str) -> Result<(), String> {
    let got: pb::SuggestTasksResponse = call(client, "SuggestTasks", post_tasks::suggest_request(post))?;
    shared.state.lock().unwrap().suggestions.insert(post.to_string(), post_tasks::suggestions(&got));
    shared.changed();
    Ok(())
}

pub(crate) fn link(shared: &Arc<Shared>, client: &Client, post: &str, task: &str, on: bool) -> Result<(), String> {
    if find(&shared.state.lock().unwrap(), post).is_none() {
        return Err("That post isn't loaded here".into());
    }
    let (p, name) = (post.to_string(), task.to_string());
    let line = if on { post_tasks::LINK_REFUSED } else { post_tasks::UNLINK_REFUSED };
    send(shared, client, Job {
        method: if on { "LinkPost" } else { "UnlinkPost" },
        req: post_tasks::link_request(post, task),
        late: None,
        back: Box::new(move |_, e| Some(format!("{line} {name}: {}", words(e)))),
        took: Box::new(move |st, v| {
            let Some(answered) = v.get("post").cloned().and_then(|x| serde_json::from_value::<pb::Post>(x).ok()) else { return };
            if let Some((_, mut shown)) = find(st, &p) {
                shown.tasks = answered.tasks;
                show(st, &p, Some(&shown));
            }
            // what core suggests leaves out the tasks it has: asked again next time
            st.suggestions.remove(&p);
            st.asked.remove(&Want::Suggest(p.clone()));
        }),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use next_board::Board;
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

    /// A stand-in core: ch_9 with velocity's post_1; SuggestTasks says VEL-5 then VEL-6; LinkPost answers the post with
    /// its task, or (refusing) a 422.
    fn board(refuse: Arc<AtomicBool>, writes: Writes) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = next_device::stand_in::core_parallel(move |method, path, body| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            let post = |tasks: Value| json!({"id": "post_1", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"},
                "blocks": [{"text": {"markdown": "the relay is slow"}}], "tasks": tasks});
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "grp_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]})),
                ("GET", "/v1/workspaces/ws_1/threads") => (200, json!({"threads": [{"id": "ch_9", "title": "Planning", "channel": {"id": "grp_2"}}]})),
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [post(json!([]))]})),
                ("GET", r) if r.starts_with("/v1/workspaces/ws_1/posts/post_") => (200, json!({"post": {"id": "post_1", "channel": {"id": "ch_9"}}})),
                ("POST", "/v1/workspaces/ws_1/tasks:suggest") => (200, json!({"suggestions": [
                    {"task": {"id": "task_5"}, "score": 0.8, "why": "linked in this channel"}, {"task": {"id": "task_6"}, "score": 0.3, "why": "matches 'relay'"}],
                    "linked": {"tasks": [{"id": "task_5", "ref": "VEL-5", "title": "Keys"}, {"id": "task_6", "ref": "VEL-6", "title": "Relay"}]}})),
                ("POST", r) if r.ends_with(":link") => {
                    if refuse.load(Ordering::SeqCst) {
                        return (422, json!({"error": {"code": "invalid_request", "message": "not that one"}}));
                    }
                    let name = body["task"]["name"].as_str().unwrap_or_default().to_string();
                    (200, json!({"post": post(json!([{"id": "task_5", "name": name}]))}))
                }
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok").with_writes(writes);
        until("the first load", || b.loaded());
        b.threads("grp_2");
        until("the channel's threads", || b.threads("grp_2").len() == 1);
        b.posts("ch_9");
        until("the thread's posts", || b.posts("ch_9").len() == 1);
        (b, seen)
    }

    fn tasks(b: &LiveBoard) -> Vec<String> {
        b.posts("ch_9").first().map(|p| p.tasks.iter().map(|t| t.name.clone()).collect()).unwrap_or_default()
    }

    fn sent(seen: &next_device::stand_in::Seen, end: &str) -> Vec<(String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, p, _)| m == "POST" && p.split('?').next().unwrap_or(p).ends_with(end)).map(|(_, p, b)| (p.clone(), b.clone())).collect()
    }

    /// The picker's suggestions: SuggestTasks for the post (eight at most, as Swift asks), asked once and kept, each with its ref, title
    /// and why, best first. Link: LinkPost {post, task} on the post's path; the chip comes with core's answer.
    #[test]
    fn suggestions_come_from_core_once_and_a_link_brings_the_chip_with_cores_answer() {
        let (mut b, seen) = board(Arc::default(), Writes::All);
        assert!(b.task_suggestions("post_1").is_none(), "asked, not here yet");
        until("core's suggestions", || b.task_suggestions("post_1").is_some());
        let s = b.task_suggestions("post_1").unwrap();
        assert_eq!(s.iter().map(|s| (s.task_ref.as_str(), s.title.as_str(), s.why.as_str())).collect::<Vec<_>>(),
            [("VEL-5", "Keys", "linked in this channel"), ("VEL-6", "Relay", "matches 'relay'")]);
        let asked = sent(&seen, "tasks:suggest");
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].1["post"]["id"].clone(), asked[0].1["limit"].clone()), (json!("post_1"), json!(8)));
        b.link_post("post_1", "VEL-5").unwrap();
        until("LinkPost", || !sent(&seen, ":link").is_empty());
        let (path, body) = sent(&seen, ":link")[0].clone();
        assert!(path.contains("/posts/post_1:link"), "{path}");
        assert_eq!(body["task"], json!({"name": "VEL-5"}));
        until("the chip, from core's answer", || tasks(&b) == ["VEL-5"]);
        assert!(b.take_refused().is_empty());
    }

    /// A link core turns down says so in Swift's words, and the post keeps its tasks; one held to another thread is
    /// refused before anything goes.
    #[test]
    fn a_refused_link_says_why_and_a_scratch_client_links_only_in_its_thread() {
        let refuse = Arc::new(AtomicBool::new(true));
        let (mut b, seen) = board(refuse.clone(), Writes::All);
        b.link_post("post_1", "VEL-5").unwrap();
        until("the refusal", || !sent(&seen, ":link").is_empty());
        let mut lines = vec![];
        until("its line", || {
            lines.extend(b.take_refused());
            !lines.is_empty()
        });
        assert!(lines[0].starts_with("Couldn't link to VEL-5: ") && lines[0].contains("not that one"), "{lines:?}");
        assert!(tasks(&b).is_empty());
        let (mut held, seen) = board(refuse, Writes::Thread("ch_43983".into()));
        assert!(held.link_post("post_1", "VEL-5").is_err(), "another thread's post");
        assert!(held.unlink_post("post_1", "VEL-5").is_err());
        std::thread::sleep(Duration::from_millis(200));
        assert!(sent(&seen, ":link").is_empty() && sent(&seen, ":unlink").is_empty(), "nothing sent");
    }
}
