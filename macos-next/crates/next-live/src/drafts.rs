//! Agents' posts as they write them (MB-1206, docs/dev/stream.md "Drafts"), unless `app.posts.live` is false. The stream's
//! `drafts_held` names the channels and side threads shown lately, and core sends each post being written there, its
//! whole text so far every time. A draft is kept here only, never on this Mac's disk, and isn't a post: it's not read,
//! counted or notified. When core says which post it became, it stays till that post is here, so the one takes the
//! other's place in one draw.

use std::time::{Duration, Instant};

use next_board::{Draft, LIVE_POSTS_KEY, Post, pb};
use serde_json::{Value, json};

use crate::Shared;

/// the channels, and the side threads, core is asked for at once (stream.proto's most)
const HELD: usize = 50;
/// one not heard of for this long is gone: its agent's machine says it again every 10 s, and core gives it 30
const SILENT: Duration = Duration::from_secs(40);
/// a post core named that hasn't come by now came some other way, or never will
const LATE: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct Drafts {
    /// the places named in the stream's `drafts_held`, the last shown last
    channels: Vec<String>,
    threads: Vec<String>,
    rows: Vec<Row>,
}

impl Drafts {
    pub(crate) fn any(&self) -> bool {
        !self.rows.is_empty()
    }
}

struct Row {
    /// its run and call
    key: (String, String),
    channel: String,
    thread: Option<String>,
    draft: Draft,
    heard: Instant,
}

fn held_frame(d: &Drafts) -> Value {
    let refs = |ids: &[String]| ids.iter().map(|t| json!({"id": t})).collect::<Vec<_>>();
    json!({"draftsHeld": {"channels": refs(&d.channels), "threads": refs(&d.threads)}})
}

/// What's being written in a channel's main stream, or in `root`'s side thread; asked for from now on.
pub(crate) fn shown(shared: &Shared, thread: &str, root: Option<&str>) -> Vec<Draft> {
    // core sends only the settings you've set, so one it doesn't send is at its default, on; off till yours are here
    let on = shared.state.lock().unwrap().config.as_ref().is_some_and(|c| c.values.get(LIVE_POSTS_KEY).and_then(Value::as_bool) != Some(false));
    let mut d = shared.drafts.lock().unwrap();
    if !on {
        if !d.channels.is_empty() || !d.threads.is_empty() {
            *d = Drafts::default();
            shared.up.send(&held_frame(&d));
        }
        return vec![];
    }
    let (held, id) = match root {
        Some(root) => (&mut d.threads, root),
        None => (&mut d.channels, thread),
    };
    if !held.iter().any(|h| h == id) {
        held.push(id.to_string());
        let gone = (held.len() > HELD).then(|| held.remove(0));
        // core says nothing more of what's let go
        d.rows.retain(|r| gone.as_deref() != Some(r.thread.as_deref().unwrap_or(&r.channel)));
        shared.up.send(&held_frame(&d));
    }
    d.rows.iter().filter(|r| r.channel == thread && r.thread.as_deref() == root).map(|r| r.draft.clone()).collect()
}

/// A `draft` frame from core.
pub(crate) fn heard(shared: &Shared, f: &Value) {
    let id = |k: &str| f[k]["id"].as_str().map(str::to_string);
    let (Some(run), Some(call)) = (id("run"), f["call"].as_str()) else { return };
    let key = (run, call.to_string());
    let mut d = shared.drafts.lock().unwrap();
    let at = d.rows.iter().position(|r| r.key == key);
    if let Some(end) = f.get("end") {
        let Some(at) = at else { return };
        match end["post"]["id"].as_str() {
            Some(post) => {
                d.rows[at].draft.became = Some(post.to_string());
                d.rows[at].heard = Instant::now();
                return; // it looks the same
            }
            None => drop(d.rows.remove(at)),
        }
    } else {
        let Some(channel) = id("channel") else { return };
        let blocks = f["words"]["parts"].as_array().into_iter().flatten().map(block).collect::<Vec<_>>();
        match at {
            Some(at) => {
                let r = &mut d.rows[at];
                r.heard = Instant::now();
                if r.draft.became.is_some() || r.draft.post.blocks == blocks {
                    return;
                }
                r.draft.post.blocks = blocks;
            }
            None => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                let post = Post {
                    id: format!("draft_{}_{}", key.0, key.1),
                    author: pb::MemberRef { id: id("author").unwrap_or_default(), name: f["author"]["name"].as_str().unwrap_or_default().into(), ..Default::default() }.into(),
                    created_at: buffa_types::google::protobuf::Timestamp { seconds: now, ..Default::default() }.into(),
                    blocks,
                    ..Default::default()
                };
                d.rows.push(Row { key, channel, thread: id("inThread"), draft: Draft { post, became: None }, heard: Instant::now() });
            }
        }
    }
    drop(d);
    shared.changed();
}

/// A part as the block it will be: its words, or a word for what isn't words.
fn block(part: &Value) -> pb::Block {
    let markdown = match part["text"].as_str() {
        Some(t) => t.to_string(),
        None => format!("*{}…*", part["other"].as_str().unwrap_or("block")),
    };
    pb::Block { family: Some(pb::Text { markdown, ..Default::default() }.into()), ..Default::default() }
}

/// A post is here: the draft it was goes.
pub(crate) fn posted(shared: &Shared, post: &str) {
    shared.drafts.lock().unwrap().rows.retain(|r| r.draft.became.as_deref() != Some(post));
}

/// The stream reconnected: core forgot what was held, and what was shown here, so an end missed meanwhile never comes.
/// The rows go, and core says again what's still being written.
pub(crate) fn rehold(shared: &Shared) {
    let mut d = shared.drafts.lock().unwrap();
    let gone = !std::mem::take(&mut d.rows).is_empty();
    if !d.channels.is_empty() || !d.threads.is_empty() {
        shared.up.send(&held_frame(&d));
    }
    drop(d);
    if gone {
        shared.changed();
    }
}

/// Once a second: those not heard of for too long go.
pub(crate) fn sweep(shared: &Shared) {
    let mut d = shared.drafts.lock().unwrap();
    let n = d.rows.len();
    d.rows.retain(|r| r.heard.elapsed() < if r.draft.became.is_some() { LATE } else { SILENT });
    let gone = d.rows.len() < n;
    drop(d);
    if gone {
        shared.changed();
    }
}

#[cfg(test)]
mod tests {
    use next_board::Board;

    use super::*;
    use crate::LiveBoard;

    /// a board with nothing behind it, and your settings as given
    fn board(live: bool) -> LiveBoard {
        let b = LiveBoard::open("http://127.0.0.1:9", "tok");
        set(&b, live);
        b
    }

    fn set(b: &LiveBoard, live: bool) {
        let mut st = b.shared.state.lock().unwrap();
        st.config = Some(Default::default());
        st.config.as_mut().unwrap().values.insert(LIVE_POSTS_KEY.into(), live.into());
    }

    fn held(b: &LiveBoard) -> (Vec<String>, Vec<String>) {
        let d = b.shared.drafts.lock().unwrap();
        (d.channels.clone(), d.threads.clone())
    }

    fn words(b: &LiveBoard) -> Vec<String> {
        b.drafts("ch_649", Some("post_123142")).iter().map(|d| next_board::post_text(&d.post)).collect()
    }

    /// The frames as stream.proto's fixture has them: the words core sends, then its end with the post.
    #[test]
    fn a_draft_shows_where_its_written_and_stays_till_its_post_is_here() {
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/draft.json")).unwrap();
        let from_core: Vec<Value> = fixture["frames"].as_array().unwrap().iter().filter(|f| f["from"] == "core").map(|f| f["typed"]["draft"].clone()).collect();
        let said = from_core.iter().find(|f| f.get("words").is_some()).expect("core's words").clone();
        let b = board(true);
        assert!(words(&b).is_empty());
        assert_eq!(held(&b), (vec![], vec!["post_123142".to_string()]), "asked for as it's shown");
        heard(&b.shared, &said);
        assert_eq!(words(&b), ["Two runs 🌊\n*chart…*\nNext:"]);
        let d = &b.drafts("ch_649", Some("post_123142"))[0];
        assert_eq!(d.post.author.as_option().map(|a| (a.id.as_str(), a.name.as_str())), Some(("mem_22578", "livewords")));
        assert!(b.drafts("ch_649", None).is_empty(), "a reply isn't in the channel");
        // more of it takes its place
        let mut more = said.clone();
        more["words"]["parts"] = json!([{"text": "Three runs"}]);
        heard(&b.shared, &more);
        assert_eq!(words(&b), ["Three runs"]);
        // the post it became: the row stays as it is till that post is here
        let mut end = said.clone();
        end.as_object_mut().unwrap().remove("words");
        end["end"] = json!({"post": {"id": "post_9"}});
        heard(&b.shared, &end);
        heard(&b.shared, &said);
        let d = b.drafts("ch_649", Some("post_123142"));
        assert_eq!((d.len(), d[0].became.as_deref(), words(&b)[0].as_str()), (1, Some("post_9"), "Three runs"), "late words change nothing");
        posted(&b.shared, "post_9");
        assert!(words(&b).is_empty());
        // one that ends with no post goes at once
        heard(&b.shared, &said);
        end["end"] = json!({});
        heard(&b.shared, &end);
        assert!(words(&b).is_empty());
    }

    /// Its end may have been missed while the stream was down: the row goes, its place is still asked for, and what core
    /// says again shows again.
    #[test]
    fn after_a_reconnect_only_what_core_says_again_shows() {
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/draft.json")).unwrap();
        let said = fixture["frames"].as_array().unwrap().iter().filter(|f| f["from"] == "core").map(|f| &f["typed"]["draft"]).find(|f| f.get("words").is_some()).unwrap();
        let b = board(true);
        words(&b);
        heard(&b.shared, said);
        assert_eq!(words(&b).len(), 1);
        rehold(&b.shared);
        assert!(words(&b).is_empty());
        assert_eq!(held(&b), (vec![], vec!["post_123142".to_string()]));
        heard(&b.shared, said);
        assert_eq!(words(&b).len(), 1);
    }

    /// Core sends only the settings someone has set, so none sent is on. Before they're here, it's off: they may say so.
    #[test]
    fn unset_is_on_once_your_settings_are_here() {
        let b = LiveBoard::open("http://127.0.0.1:9", "tok");
        b.shared.state.lock().unwrap().config = None;
        b.drafts("ch_1", None);
        assert_eq!(held(&b), (vec![], vec![]));
        b.shared.state.lock().unwrap().config = Some(Default::default());
        b.drafts("ch_1", None);
        assert_eq!(held(&b), (vec!["ch_1".to_string()], vec![]));
        set(&b, false);
        b.drafts("ch_1", None);
        assert_eq!(held(&b), (vec![], vec![]));
    }

    #[test]
    fn off_nothing_is_asked_for_and_turned_off_what_was_goes() {
        let b = board(false);
        assert!(b.drafts("ch_1", None).is_empty());
        assert_eq!(held(&b), (vec![], vec![]));
        set(&b, true);
        for i in 0..HELD + 2 {
            b.drafts(&format!("ch_{i}"), None);
        }
        let (channels, _) = held(&b);
        assert_eq!((channels.len(), channels[0].as_str()), (HELD, "ch_2"), "the last shown, no more than core takes");
        set(&b, false);
        b.drafts("ch_5", None);
        assert_eq!(held(&b), (vec![], vec![]));
        let fixture: Value = serde_json::from_str(include_str!("../../../../proto/fixtures/stream/drafts_held.json")).unwrap();
        let typed = &fixture["frames"][0]["typed"];
        let ids = |k: &str| typed["draftsHeld"][k].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(&held_frame(&Drafts { channels: ids("channels"), threads: ids("threads"), rows: vec![] }), typed);
    }
}
