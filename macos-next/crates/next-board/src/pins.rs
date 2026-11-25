//! Your pinned posts and threads (docs/dev/pins.md, MB-624; next-pinned): core's list (`ListPostPins`, the
//! newest pin first) with what each names from its answer's `linked`, as the Swift app's `PostPin` reads it
//! (ios/MessageBoard/Support/PostPins.swift). Yours alone, like bookmarks: a post, or a thread's first post with its
//! thread. Next's own names are the old ones until VEL-186: a pin's `thread` is its channel's id, its `side` is core's
//! `with_thread`, and its `thread_title` is the channel's name. A pin whose post was deleted since stays, `missing`, its excerpt empty; one by someone who's gone has no
//! author. Pinning and unpinning are writes: `Board::pin_post` and `unpin_post` (writes.rs).

use crate::pb;

pub use pb::{ListPostPinsResponse, PostPin};

/// One of your pins, as its row shows it and where it opens (Swift's `PostPin`).
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    /// the post pinned (`post_412`)
    pub post: String,
    /// its channel (`ch_28818`)
    pub thread: String,
    /// nothing is above a channel: always None (the field goes with VEL-186)
    pub channel: Option<String>,
    /// a reply's: the thread it's in, by its first post
    pub in_thread: Option<String>,
    /// pinned with its thread (core's `with_thread`): it opens there
    pub side: bool,
    /// when you pinned it (unix seconds)
    pub pinned_at: i64,
    /// who wrote it, their handle; None: someone who's gone (not in core's `linked`)
    pub author: Option<String>,
    /// how they're named: their name, else `@handle`, else "someone who's gone"
    pub author_name: String,
    /// its words on one line, at most 200 characters; empty once it's deleted
    pub excerpt: String,
    /// its channel's name ("pm-velocity"), as core's `linked` names it; "" when it doesn't, and for a DM
    pub thread_title: String,
    /// "a DM" for one in a direct message, else ""
    pub channel_name: String,
    /// deleted since (or its thread or channel is): its row says so
    pub missing: bool,
    /// its side thread's newest reply, else the post's own time (unix seconds); None from a core before MB-849
    pub active_at: Option<i64>,
    /// replies by others in its side thread past where you've read it
    pub unread: i32,
}

/// Where a pin opens: its post in its thread, or its side thread beside it (Swift's `pinPlace`).
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub thread: String,
    pub post: String,
    pub side: bool,
}

impl Pin {
    /// Core's pin, named from `linked`; None without a post and a thread it can be opened by.
    pub fn from_core(p: &PostPin, linked: &pb::Linked) -> Option<Pin> {
        let post = p.post.as_option().map(|r| r.id.clone()).filter(|id| !id.is_empty())?;
        let thread = p.channel.as_option().map(|r| r.id.clone()).filter(|id| !id.is_empty())?;
        let held = linked.channels.iter().find(|c| c.id == thread);
        let dm = held.is_some_and(|c| c.kind.as_known() == Some(pb::channel::Kind::KIND_DM));
        let member = p.author.as_option().and_then(|a| linked.members.iter().find(|m| !a.id.is_empty() && m.id == a.id));
        let author = member.map(|m| m.handle.clone()).filter(|h| !h.is_empty());
        let author_name = match (member, &author) {
            (Some(m), _) if !m.name.is_empty() => m.name.clone(),
            (_, Some(h)) => format!("@{h}"),
            _ => "someone who's gone".into(),
        };
        let thread_title = held.filter(|_| !dm).and_then(|c| c.name.clone()).unwrap_or_default();
        let channel_name = if dm { "a DM".to_string() } else { String::new() };
        Some(Pin {
            post,
            thread,
            channel: None,
            in_thread: p.in_thread.as_option().map(|r| r.id.clone()).filter(|id| !id.is_empty()),
            side: p.with_thread,
            pinned_at: p.pinned_at.as_option().map(|t| t.seconds).unwrap_or(0),
            author,
            author_name,
            excerpt: p.excerpt.clone(),
            thread_title,
            channel_name,
            missing: p.missing,
            active_at: p.active_at.as_option().map(|t| t.seconds),
            unread: p.unread,
        })
    }

    /// Under its words: its channel, and that it's pinned with its thread ("Planning · with its thread").
    pub fn place(&self) -> String {
        let at: Vec<&str> = [self.thread_title.as_str(), self.channel_name.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
        at.join(" · ") + if self.side { " · with its thread" } else { "" }
    }

    /// Where it opens: a pin with its thread, that thread beside its channel; a deleted post's channel at its start, if
    /// core still names the channel (else nowhere); any other its post where it is.
    pub fn opens(&self) -> Option<Place> {
        if self.missing {
            if self.thread_title.is_empty() && self.channel_name.is_empty() {
                return None;
            }
            // its own post, which the channel no longer holds: the channel opens where it opens (a channel's id says
            // nothing of its first post's)
            return Some(Place { thread: self.thread.clone(), post: self.post.clone(), side: false });
        }
        Some(Place { thread: self.thread.clone(), post: self.post.clone(), side: self.side })
    }
}

/// Core's answer as pins, the newest pin first (the same time keeps core's order); one with no post or thread is left
/// out.
pub fn pins_of(r: &ListPostPinsResponse) -> Vec<Pin> {
    let mut out: Vec<Pin> = r.post_pins.iter().filter_map(|p| Pin::from_core(p, &r.linked)).collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.pinned_at));
    out
}

/// The fixture's pins (fixtures/pins.json, in ListPostPins' shape): posts and threads of its channels, one deleted
/// since, one in a DM and one whose author has gone.
pub fn fixture() -> Vec<Pin> {
    pins_of(&serde_json::from_str(PINS).expect("a ListPostPins answer the API's types read"))
}

const PINS: &str = include_str!("../fixtures/pins.json");

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::from;

    #[test]
    fn the_newest_pin_first_whatever_order_core_sends() {
        let ids = |l: &[Pin]| l.iter().map(|p| p.post.clone()).collect::<Vec<_>>();
        let fixture = fixture();
        assert_eq!(ids(&fixture), ["post_37436", "post_30065", "post_50000", "post_29600", "post_17425", "post_28841"]);
        // core's order turned round, and two pinned at once: by when, and the same time keeps core's order
        let mut r: ListPostPinsResponse = serde_json::from_str(PINS).unwrap();
        r.post_pins.reverse();
        r.post_pins[0].pinned_at = r.post_pins[1].pinned_at.clone();
        let got = pins_of(&r);
        assert_eq!(ids(&got), ["post_37436", "post_30065", "post_50000", "post_29600", "post_28841", "post_17425"]);
    }

    #[test]
    fn a_pin_with_its_thread_opens_it_and_says_so() {
        let pins = fixture();
        let side = &pins[0];
        assert!(side.side && !side.missing);
        assert_eq!((side.author.as_deref(), side.author_name.as_str()), (Some("james"), "James"));
        assert_eq!(side.excerpt, "@velocity please share as a spacesheep space");
        assert_eq!(side.place(), "Planning · with its thread");
        assert_eq!(side.opens(), Some(Place { thread: "ch_28818".into(), post: "post_37436".into(), side: true }));
        assert_eq!((side.active_at, side.unread), (Some(1_793_876_414), 3));
        // a post alone opens where it is; one in a DM says so
        let dm = &pins[2];
        assert_eq!(dm.place(), "a DM");
        assert_eq!(dm.opens(), Some(Place { thread: "ch_35001".into(), post: "post_50000".into(), side: false }));
        assert_eq!(pins[1].excerpt.chars().count(), 200, "core's excerpt, as it is");
    }

    #[test]
    fn a_pin_whose_post_is_gone_stays_and_opens_its_thread() {
        let pins = fixture();
        let gone = &pins[3];
        assert!(gone.missing);
        assert_eq!(gone.excerpt, "");
        assert_eq!(gone.author_name, "Corequery");
        assert_eq!(gone.opens(), Some(Place { thread: "ch_28818".into(), post: "post_29600".into(), side: false }), "its channel");
        // its channel gone too: nowhere to open
        let r: ListPostPinsResponse = from(json!({"postPins": [{"post": {"id": "post_7"}, "channel": {"id": "ch_6"}, "missing": true,
            "pinnedAt": "2026-11-01T00:00:00Z"}]}));
        let p = &pins_of(&r)[0];
        assert_eq!((p.opens(), p.place(), p.in_thread.clone()), (None, String::new(), None));
        // someone who's gone: not in linked
        assert_eq!((pins[5].author.clone(), pins[5].author_name.as_str()), (None, "someone who's gone"));
        // no post or no thread: not a pin anyone can open, so not listed
        let r: ListPostPinsResponse = from(json!({"postPins": [{"channel": {"id": "ch_6"}}, {"post": {"id": "post_8"}}]}));
        assert!(pins_of(&r).is_empty());
    }
}
