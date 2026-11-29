//! A call's pane, as this device has it (VEL-109; docs/dev/call.md): what its events say (direction 4: who's in, who's
//! talking, the captions, what's shown, the hands, the shares, the end), and the feed the call view reads it from.
//!
//! - [`CallRoom`] is Swift's CallRoom (ios/MessageBoard/Panes/PaneCall.swift): plain values, an event at a time. A kind
//!   or a field this app doesn't know is passed over.
//! - [`CallFeed`] is what the call view asks of a call's pane: its path, the room, your mute and hand there, and why the
//!   sound couldn't start. The live board's comes from next-call's media (a direct path, the sound card), made from the
//!   [`CallPane`] the node opened; the fixture's is [`ScriptedFeed`], a call whose events a test or keys-smoke sends.
//! - [`CallPane`] is what the media needs to reach the node: the pane, its key, the sound's formats, where to dial.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};

/// Who someone is in a call, as its events say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Person,
    Agent,
}

impl Role {
    fn of(v: Option<&Value>) -> Role {
        match v.and_then(Value::as_str) {
            Some("agent") => Role::Agent,
            _ => Role::Person,
        }
    }
}

/// Someone in the call, as its events say (by handle, as core gives it in `pane.open`'s `viewer.person`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomMember {
    pub handle: String,
    pub role: Role,
    pub speaking: bool,
    /// a hand up, from the call's `floor` (an agent's, or another person's); this device's own is the feed's `hand`
    pub hand: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caption {
    pub id: String,
    pub handle: String,
    pub text: String,
    pub r#final: bool,
    /// its final came shorter than what was heard before it: the agent was cut off there (a barge-in)
    pub cut: bool,
}

/// What someone showed mid-call: one block (blocks v2, with an `id`), replaced by another with its id.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub handle: Option<String>,
    pub block: Map<String, Value>,
}

impl Shown {
    pub fn id(&self) -> &str {
        self.block.get("id").and_then(Value::as_str).unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareKind {
    Camera,
    Screen,
    Pane,
}

/// What someone shares (call-video.md, "The `share` event"): drawn on the stage from the direction-7 frames under its
/// `no`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomShare {
    pub id: String,
    pub no: u16,
    pub handle: String,
    pub kind: ShareKind,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    /// `ended`, `error` or `shutdown`
    pub reason: String,
    /// who ended it for everyone (with `ended`)
    pub by: Option<String>,
}

/// A barge-in: the node dropped the agents' voice through `through` (None: all of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flush {
    pub through: Option<u64>,
}

/// The call as its events tell it. Events have no seq of their own: each shows as it comes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallRoom {
    /// in the order they joined
    members: Vec<RoomMember>,
    /// in the order each was first heard: the newest last
    captions: Vec<Caption>,
    /// the newest last
    shown: Vec<Shown>,
    /// live, in the order each started
    shares: Vec<RoomShare>,
    ended: Option<Ended>,
}

impl CallRoom {
    /// captions kept, blocks, and shares (core's own most is a camera and a screen a person, and 4 panes)
    pub const MOST_CAPTIONS: usize = 200;
    pub const MOST_SHOWN: usize = 20;
    pub const MOST_SHARES: usize = 16;

    pub fn members(&self) -> &[RoomMember] {
        &self.members
    }
    pub fn captions(&self) -> &[Caption] {
        &self.captions
    }
    pub fn shown(&self) -> &[Shown] {
        &self.shown
    }
    pub fn shares(&self) -> &[RoomShare] {
        &self.shares
    }
    pub fn ended(&self) -> Option<&Ended> {
        self.ended.as_ref()
    }

    /// who's talking now
    pub fn speaking(&self) -> Vec<&str> {
        self.members.iter().filter(|m| m.speaking).map(|m| m.handle.as_str()).collect()
    }

    /// whose hand is up, as the call's `floor` last said
    pub fn hands(&self) -> BTreeSet<&str> {
        self.members.iter().filter(|m| m.hand).map(|m| m.handle.as_str()).collect()
    }

    /// What an event changes. `flush` is the sound's: it changes nothing here, and comes back so the player drops what
    /// it holds; every other event gives None.
    pub fn take(&mut self, event: &Value) -> Option<Flush> {
        let handle = event.get("handle").and_then(Value::as_str).filter(|h| !h.is_empty()).map(str::to_string);
        match event.get("kind").and_then(Value::as_str) {
            Some("joined") => {
                let handle = handle?;
                let role = Role::of(event.get("role"));
                match self.members.iter_mut().find(|m| m.handle == handle) {
                    Some(m) => m.role = role,
                    None => self.members.push(RoomMember { handle, role, speaking: false, hand: false }),
                }
            }
            Some("left") => {
                let handle = handle?;
                self.members.retain(|m| m.handle != handle);
                // a share ends as its person leaves
                self.shares.retain(|s| s.handle != handle);
            }
            Some("members") => {
                // a replay's first (each path that attaches): the whole list; anyone not in it has left. Who's talking
                // and whose hand is up come after it, in `speaking` and `floor`
                let list = event.get("members")?.as_array()?;
                let mut seen = BTreeSet::new();
                self.members = list
                    .iter()
                    .filter_map(|m| {
                        let h = m.get("handle")?.as_str().filter(|h| !h.is_empty())?;
                        seen.insert(h.to_string()).then(|| RoomMember { handle: h.to_string(), role: Role::of(m.get("role")), speaking: false, hand: false })
                    })
                    .collect();
                // the replay's `share {on: true}`s follow it
                self.shares.clear();
            }
            Some("speaking") => {
                let handle = handle?;
                let on = event.get("on")?.as_bool()?;
                match self.members.iter_mut().find(|m| m.handle == handle) {
                    Some(m) => m.speaking = on,
                    // heard before its `joined`
                    None if on => self.members.push(RoomMember { handle, role: Role::Person, speaking: true, hand: false }),
                    None => {}
                }
            }
            Some("caption") => {
                let handle = handle?;
                let id = event.get("id")?.as_str().filter(|i| !i.is_empty())?.to_string();
                let text = event.get("text")?.as_str()?.to_string();
                let r#final = event.get("final").and_then(Value::as_bool).unwrap_or(false);
                match self.captions.iter_mut().find(|c| c.id == id) {
                    // after its final, nothing more
                    Some(c) if c.r#final => {}
                    Some(c) => {
                        let before = std::mem::replace(&mut c.text, text);
                        c.r#final = r#final;
                        c.cut = r#final && cut_short(&c.text, &before);
                    }
                    None => {
                        self.captions.push(Caption { id, handle, text, r#final, cut: false });
                        let over = self.captions.len().saturating_sub(Self::MOST_CAPTIONS);
                        self.captions.drain(..over);
                    }
                }
            }
            Some("block") => {
                let block = event.get("block")?.as_object()?;
                let id = block.get("id")?.as_str().filter(|i| !i.is_empty())?;
                let new = Shown { handle, block: block.clone() };
                match self.shown.iter_mut().find(|s| s.id() == id) {
                    Some(s) => *s = new,
                    None => {
                        self.shown.push(new);
                        let over = self.shown.len().saturating_sub(Self::MOST_SHOWN);
                        self.shown.drain(..over);
                    }
                }
            }
            Some("floor") => {
                // who has a hand up: drawn when it says, passed over when it doesn't
                let hands = event.get("hands")?.as_array()?;
                let up: BTreeSet<&str> = hands.iter().filter_map(Value::as_str).collect();
                for m in &mut self.members {
                    m.hand = up.contains(m.handle.as_str());
                }
            }
            Some("share") => {
                // on: on the stage (its first frame reached the node, or a replay); off: gone. A `no` takes the place of
                // another share's under it, which can't be live then
                let handle = handle?;
                let id = event.get("id")?.as_str().filter(|i| !i.is_empty())?.to_string();
                let on = event.get("on")?.as_bool()?;
                self.shares.retain(|s| s.id != id);
                if !on {
                    return None;
                }
                let no = event.get("no").and_then(Value::as_u64).filter(|n| (1..=u16::MAX as u64).contains(n))? as u16;
                let kind = match event.get("share").and_then(Value::as_str)? {
                    "camera" => ShareKind::Camera,
                    "screen" => ShareKind::Screen,
                    "pane" => ShareKind::Pane,
                    _ => return None,
                };
                self.shares.retain(|s| s.no != no);
                let title = event.get("title").and_then(Value::as_str).unwrap_or("").to_string();
                self.shares.push(RoomShare { id, no, handle, kind, title });
                let over = self.shares.len().saturating_sub(Self::MOST_SHARES);
                self.shares.drain(..over);
            }
            Some("flush") => return Some(Flush { through: event.get("through").and_then(Value::as_u64) }),
            Some("ended") => {
                let reason = event.get("reason").and_then(Value::as_str).unwrap_or("ended").to_string();
                let by = event.get("by").and_then(Value::as_str).map(str::to_string);
                self.ended = Some(Ended { reason, by });
                self.shares.clear();
                self.hush();
            }
            _ => {}
        }
        None
    }

    /// Nobody's talking: the call's sound stopped here. Ended, nobody's hand is up either.
    pub fn hush(&mut self) {
        let ended = self.ended.is_some();
        for m in &mut self.members {
            m.speaking = false;
            if ended {
                m.hand = false;
            }
        }
    }
}

/// The final holds less than what was heard before it: the start of it, cut off (voicelab, 17032 [17581]).
pub fn cut_short(r#final: &str, partial: &str) -> bool {
    let (f, p) = (r#final.trim(), partial.trim());
    f.chars().count() < p.chars().count() && p.starts_with(f)
}

/// What `ended` says in words, as the call's note line has it (CallRoom.words): who ended it, or why. `name` says a
/// handle as the board names them.
pub fn ended_note(e: &Ended, me: &str, name: &dyn Fn(&str) -> String) -> String {
    match e.reason.as_str() {
        "error" => "The call ended: something went wrong on its machine.".into(),
        "shutdown" => "The call ended: its machine stopped it.".into(),
        _ => match e.by.as_deref() {
            None => "The call ended.".into(),
            Some(by) if by == me => "You ended the call.".into(),
            Some(by) => format!("{} ended the call.", name(by)),
        },
    }
}

/// How a call pane's path is going.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathState {
    /// trying, and not yet long enough to say there's none
    Connecting,
    /// attached: straight to the node (`relayed` false), or through an iroh relay
    Attached { relayed: bool },
    /// none attached for 10 s since it opened or the last one dropped: why each place failed ("ws 192.168.1.20: refused
    /// · iroh: not built in"), else nothing to say. It keeps trying.
    NoPath { problem: Option<String> },
}

/// What a call's pane shows now, as its feed has it.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedNow {
    pub path: PathState,
    /// when the first path attached (seconds since 1970): the call's clock
    pub since: Option<i64>,
    pub room: CallRoom,
    /// the mic is off here: nothing goes up
    pub muted: bool,
    /// your hand is up here
    pub hand: bool,
    /// the sound couldn't start (no microphone, it was refused, the format): why, in a few words
    pub sound_problem: Option<String>,
    /// the pane closed, and why (the node's `closed` reason, or core's)
    pub closed: Option<String>,
}

impl Default for FeedNow {
    fn default() -> FeedNow {
        FeedNow { path: PathState::Connecting, since: None, room: CallRoom::default(), muted: false, hand: false, sound_problem: None, closed: None }
    }
}

impl FeedNow {
    /// Its header (CallFeed.line): how long it's been going and how the path's going; how it ended, once it has.
    /// `machine` is the call's machine by name.
    pub fn line(&self, now: i64, machine: &str, me: &str, name: &dyn Fn(&str) -> String) -> String {
        if let Some(e) = self.room.ended() {
            return ended_note(e, me, name);
        }
        match &self.path {
            PathState::Connecting => "connecting…".into(),
            PathState::NoPath { problem } => match problem {
                Some(p) => format!("No direct path to {machine} · {p}"),
                None => format!("No direct path to {machine}"),
            },
            PathState::Attached { relayed } => {
                let how = if *relayed { "via relay" } else { "direct" };
                match self.since {
                    Some(s) => format!("{} · {how}", crate::calls::clock(now - s)),
                    None => how.into(),
                }
            }
        }
    }
}

/// What the call view asks of a call's pane. Every method is cheap and never waits: the view calls them as it draws.
pub trait CallFeed: Send + Sync {
    /// what it shows now
    fn now(&self) -> FeedNow;
    /// moves each time `now` would say something new: the view draws again when it does
    fn version(&self) -> u64;
    /// your mic off (`true`) or on: at once here, and to the node (direction 5's `mute`). Muted, nothing goes up.
    fn set_muted(&self, on: bool);
    /// your hand: at once here, and to the node (`hand`)
    fn set_hand(&self, up: bool);
    /// the call's panel let it go (Leave, Close, the call ended): its paths and its sound stop
    fn close(&self);
    /// the node says where it listens now (`paneCtl direct`): with no path attached, try there at once
    fn direct(&self, _direct: Direct) {}
    /// core or the node closed the pane (`paneCtl closed`), and why: it stops, and says so
    fn closed(&self, _reason: &str) {
        self.close()
    }
    /// the newest picture of someone else's share, by its `no` (call-video.md, direction 7), for the stage; None
    /// before its first
    fn picture(&self, _no: u16) -> Option<Arc<crate::VideoPicture>> {
        None
    }
    /// a frame of one of your shares, to go up (direction 6): a whole JPEG of `width` × `height`, captured then (unix
    /// ms). Newest wins: one still waiting is replaced.
    fn send_share(&self, _no: u16, _jpeg: Vec<u8>, _width: u16, _height: u16, _captured_ms: u64) {}
    /// one of your shares has ended here: nothing more of it goes up
    fn end_share(&self, _no: u16) {}
}

/// The sound one way, as the node's `opened` says it (call.md): `opus`, its rate and channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    pub codec: String,
    pub rate: u32,
    pub channels: u8,
}

impl Sound {
    /// One this app plays and records: Opus, at a rate Opus takes, one or two channels.
    pub fn playable(&self) -> bool {
        self.codec == "opus" && [8000, 12000, 16000, 24000, 48000].contains(&self.rate) && (1..=2).contains(&self.channels)
    }
}

/// Where the node listens for its pane's paths (`opened`'s and `paneCtl direct`'s `direct`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Direct {
    /// the WebSocket's port (`ws://<addr>:<port>/call`)
    pub port: Option<u16>,
    /// at most 8, each a LAN or loopback address
    pub addrs: Vec<String>,
    /// the node's iroh endpoint id, and its relay
    pub iroh: Option<String>,
    pub relay: Option<String>,
}

/// A call pane this device opened, as its node answered (`paneCtl opened`): what the media needs to reach the node.
/// The key goes only to the media; nothing prints it.
pub struct CallPane {
    /// `pane_N`
    pub pane: String,
    /// `call_N`
    pub call: String,
    /// the call's machine, by name
    pub machine: String,
    /// this person's handle as the call names them (`viewer.person`): a `floor` without it lowers their hand
    pub me: String,
    /// the pane's 32-byte key, sealed to the machine when it was opened
    pub key: [u8; 32],
    /// the agents' voices
    pub down: Sound,
    /// what the node wants from the mic
    pub up: Sound,
    pub direct: Direct,
}

impl std::fmt::Debug for CallPane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallPane").field("pane", &self.pane).field("call", &self.call).field("machine", &self.machine).finish_non_exhaustive()
    }
}

impl Drop for CallPane {
    fn drop(&mut self) {
        self.key.fill(0);
        std::hint::black_box(&self.key);
    }
}

/// Makes a call pane's feed from what its node answered: next-call's media, which the app gives the live board.
pub type MakeFeed = Arc<dyn Fn(CallPane) -> Arc<dyn CallFeed> + Send + Sync>;

/// The fixture's call pane: attached at once, its room what `push`ed events say, your mute and hand kept, and every
/// control sent recorded (`sent`), as the node would get them. Shares' pictures are what a test sets (`set_picture`).
#[derive(Default)]
pub struct ScriptedFeed {
    state: Mutex<(FeedNow, u64)>,
    pictures: Mutex<std::collections::HashMap<u16, Arc<crate::VideoPicture>>>,
    /// the controls sent, in order: `{"kind": "mute", "on": true}`, `{"kind": "hand", "up": true}`, and `close`
    pub sent: Mutex<Vec<Value>>,
}

impl ScriptedFeed {
    /// Attached since `since`, with these events already heard.
    pub fn new(since: i64, events: &[Value]) -> Arc<ScriptedFeed> {
        let feed = ScriptedFeed::default();
        {
            let mut s = feed.state.lock().unwrap();
            s.0.path = PathState::Attached { relayed: false };
            s.0.since = Some(since);
            for e in events {
                s.0.room.take(e);
            }
        }
        Arc::new(feed)
    }

    /// An event, as the node would send it.
    pub fn push(&self, event: &Value) {
        let mut s = self.state.lock().unwrap();
        s.0.room.take(event);
        s.1 += 1;
    }

    /// The path, as a test sets it (dropped, none for 10 s, back).
    pub fn set_path(&self, path: PathState) {
        let mut s = self.state.lock().unwrap();
        s.0.path = path;
        s.1 += 1;
    }

    /// A share's newest picture, as direction 7 would bring it.
    pub fn set_picture(&self, no: u16, picture: crate::VideoPicture) {
        self.pictures.lock().unwrap().insert(no, Arc::new(picture));
        self.state.lock().unwrap().1 += 1;
    }

    /// The sound's problem, as a test sets it.
    pub fn set_sound_problem(&self, why: Option<&str>) {
        let mut s = self.state.lock().unwrap();
        s.0.sound_problem = why.map(str::to_string);
        s.1 += 1;
    }
}

impl CallFeed for ScriptedFeed {
    fn now(&self) -> FeedNow {
        self.state.lock().unwrap().0.clone()
    }

    fn version(&self) -> u64 {
        self.state.lock().unwrap().1
    }

    fn set_muted(&self, on: bool) {
        let mut s = self.state.lock().unwrap();
        s.0.muted = on;
        s.1 += 1;
        self.sent.lock().unwrap().push(serde_json::json!({"kind": "mute", "on": on}));
    }

    fn set_hand(&self, up: bool) {
        let mut s = self.state.lock().unwrap();
        s.0.hand = up;
        s.1 += 1;
        self.sent.lock().unwrap().push(serde_json::json!({"kind": "hand", "up": up}));
    }

    fn close(&self) {
        let mut s = self.state.lock().unwrap();
        if s.0.closed.is_none() {
            s.0.closed = Some("closed".into());
        }
        s.1 += 1;
        self.sent.lock().unwrap().push(serde_json::json!("close"));
    }

    fn picture(&self, no: u16) -> Option<Arc<crate::VideoPicture>> {
        self.pictures.lock().unwrap().get(&no).cloned()
    }

    fn send_share(&self, no: u16, jpeg: Vec<u8>, width: u16, height: u16, _captured_ms: u64) {
        self.sent.lock().unwrap().push(serde_json::json!({"share": no, "bytes": jpeg.len(), "width": width, "height": height}));
    }

    fn end_share(&self, no: u16) {
        self.sent.lock().unwrap().push(serde_json::json!({"unshare": no}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn who_is_in_comes_from_joined_left_and_a_replays_whole_list() {
        let mut r = CallRoom::default();
        r.take(&json!({"kind": "joined", "handle": "james", "role": "person"}));
        r.take(&json!({"kind": "joined", "handle": "velocity", "role": "agent"}));
        r.take(&json!({"kind": "joined", "handle": "velocity", "role": "agent"}));
        assert_eq!(r.members().iter().map(|m| (m.handle.as_str(), m.role)).collect::<Vec<_>>(), [("james", Role::Person), ("velocity", Role::Agent)]);
        r.take(&json!({"kind": "speaking", "handle": "airlane", "on": true}));
        assert_eq!(r.speaking(), ["airlane"], "heard before its joined");
        r.take(&json!({"kind": "share", "handle": "airlane", "id": "share_1", "no": 1, "share": "screen", "title": "Display 1", "on": true}));
        r.take(&json!({"kind": "left", "handle": "airlane"}));
        assert!(r.speaking().is_empty() && r.shares().is_empty(), "gone, its share too");
        r.take(&json!({"kind": "members", "members": [{"handle": "velocity", "role": "agent"}, {"handle": "velocity"}, {"handle": ""}, {"handle": "loupe", "role": "agent"}]}));
        assert_eq!(r.members().iter().map(|m| m.handle.as_str()).collect::<Vec<_>>(), ["velocity", "loupe"], "exactly who's in: james has left");
        assert_eq!(r.take(&json!({"kind": "joined"})), None, "no handle: passed over");
        assert_eq!(r.take(&json!({"kind": "dance", "handle": "x"})), None, "a kind it doesn't know");
    }

    #[test]
    fn a_caption_is_replaced_until_final_and_one_cut_short_says_so() {
        let mut r = CallRoom::default();
        r.take(&json!({"kind": "caption", "id": "c1", "handle": "velocity", "text": "The build is", "final": false}));
        r.take(&json!({"kind": "caption", "id": "c1", "handle": "velocity", "text": "The build is green on the", "final": false}));
        r.take(&json!({"kind": "caption", "id": "c1", "handle": "velocity", "text": "The build is", "final": true}));
        r.take(&json!({"kind": "caption", "id": "c1", "handle": "velocity", "text": "more", "final": false}));
        let c = &r.captions()[0];
        assert_eq!((c.text.as_str(), c.r#final, c.cut), ("The build is", true, true), "a barge-in: the final holds what was heard");
        r.take(&json!({"kind": "caption", "id": "c2", "handle": "james", "text": "OK", "final": true}));
        assert!(!r.captions()[1].cut);
        for i in 0..CallRoom::MOST_CAPTIONS {
            r.take(&json!({"kind": "caption", "id": format!("n{i}"), "handle": "james", "text": "x"}));
        }
        assert_eq!(r.captions().len(), CallRoom::MOST_CAPTIONS);
        assert_eq!(r.captions()[0].id, "n0", "the oldest went");
        assert!(cut_short("ab", "abc") && !cut_short("abc", "abc") && !cut_short("xy", "abc"));
    }

    #[test]
    fn shown_blocks_replace_by_id_and_hands_follow_the_floor() {
        let mut r = CallRoom::default();
        r.take(&json!({"kind": "joined", "handle": "james"}));
        r.take(&json!({"kind": "joined", "handle": "velocity", "role": "agent"}));
        r.take(&json!({"kind": "block", "handle": "velocity", "block": {"id": "b1", "text": {"markdown": "one"}}}));
        r.take(&json!({"kind": "block", "handle": "velocity", "block": {"id": "b1", "text": {"markdown": "two"}}}));
        r.take(&json!({"kind": "block", "handle": "velocity", "block": {"text": {"markdown": "no id"}}}));
        assert_eq!(r.shown().len(), 1);
        assert_eq!(r.shown()[0].block["text"]["markdown"], "two");
        r.take(&json!({"kind": "floor", "hands": ["velocity"]}));
        assert_eq!(r.hands().into_iter().collect::<Vec<_>>(), ["velocity"]);
        r.take(&json!({"kind": "floor", "hands": []}));
        assert!(r.hands().is_empty(), "a person left out has theirs lowered");
        r.take(&json!({"kind": "floor"}));
        assert!(r.hands().is_empty(), "no hands said: passed over");
    }

    #[test]
    fn shares_go_on_by_no_and_off_by_id_and_an_end_clears_them() {
        let mut r = CallRoom::default();
        let on = |id: &str, no: u64, kind: &str| json!({"kind": "share", "handle": "james", "id": id, "no": no, "share": kind, "title": "t", "on": true});
        r.take(&on("share_1", 1, "camera"));
        r.take(&on("share_2", 2, "screen"));
        r.take(&on("share_3", 1, "pane"));
        assert_eq!(r.shares().iter().map(|s| (s.id.as_str(), s.kind)).collect::<Vec<_>>(), [("share_2", ShareKind::Screen), ("share_3", ShareKind::Pane)], "a no takes another's place");
        r.take(&json!({"kind": "share", "handle": "james", "id": "share_2", "on": false}));
        assert_eq!(r.shares().len(), 1);
        r.take(&on("share_4", 0, "camera"));
        r.take(&on("share_5", 7, "hologram"));
        assert_eq!(r.shares().len(), 1, "a no out of range or a kind it doesn't know: passed over");
        assert_eq!(r.take(&json!({"kind": "flush", "through": 41})), Some(Flush { through: Some(41) }));
        assert_eq!(r.take(&json!({"kind": "flush"})), Some(Flush { through: None }));
        r.take(&json!({"kind": "joined", "handle": "velocity"}));
        r.take(&json!({"kind": "speaking", "handle": "velocity", "on": true}));
        r.take(&json!({"kind": "floor", "hands": ["velocity"]}));
        r.take(&json!({"kind": "ended", "reason": "ended", "by": "james"}));
        assert!(r.shares().is_empty() && r.speaking().is_empty() && r.hands().is_empty());
        let name = |h: &str| format!("@{h}");
        assert_eq!(ended_note(r.ended().unwrap(), "james", &name), "You ended the call.");
        assert_eq!(ended_note(r.ended().unwrap(), "loupe", &name), "@james ended the call.");
        assert_eq!(ended_note(&Ended { reason: "error".into(), by: None }, "", &name), "The call ended: something went wrong on its machine.");
        assert_eq!(ended_note(&Ended { reason: "shutdown".into(), by: None }, "", &name), "The call ended: its machine stopped it.");
        assert_eq!(ended_note(&Ended { reason: "ended".into(), by: None }, "", &name), "The call ended.");
    }

    #[test]
    fn the_header_says_the_clock_and_the_path_or_why_theres_none() {
        let name = |h: &str| h.to_string();
        let mut now = FeedNow::default();
        assert_eq!(now.line(100, "mac-m4", "james", &name), "connecting…");
        now.path = PathState::NoPath { problem: Some("ws 192.168.1.20: refused".into()) };
        assert_eq!(now.line(100, "mac-m4", "james", &name), "No direct path to mac-m4 · ws 192.168.1.20: refused");
        now.path = PathState::NoPath { problem: None };
        assert_eq!(now.line(100, "mac-m4", "james", &name), "No direct path to mac-m4");
        now.path = PathState::Attached { relayed: false };
        now.since = Some(28);
        assert_eq!(now.line(100, "mac-m4", "james", &name), "1:12 · direct");
        now.path = PathState::Attached { relayed: true };
        assert_eq!(now.line(100, "mac-m4", "james", &name), "1:12 · via relay");
        now.room.take(&json!({"kind": "ended", "reason": "shutdown"}));
        assert_eq!(now.line(100, "mac-m4", "james", &name), "The call ended: its machine stopped it.");
    }

    #[test]
    fn the_scripted_feed_keeps_mute_and_hand_and_records_what_goes_to_the_node() {
        let feed = ScriptedFeed::new(50, &[json!({"kind": "members", "members": [{"handle": "james"}, {"handle": "velocity", "role": "agent"}]})]);
        assert_eq!(feed.now().room.members().len(), 2);
        assert_eq!(feed.now().path, PathState::Attached { relayed: false });
        let v = feed.version();
        feed.set_muted(true);
        feed.set_hand(true);
        feed.push(&json!({"kind": "speaking", "handle": "velocity", "on": true}));
        assert!(feed.version() > v);
        let now = feed.now();
        assert!(now.muted && now.hand);
        assert_eq!(now.room.speaking(), ["velocity"]);
        feed.close();
        assert_eq!(feed.now().closed.as_deref(), Some("closed"));
        assert_eq!(*feed.sent.lock().unwrap(), [json!({"kind": "mute", "on": true}), json!({"kind": "hand", "up": true}), json!("close")]);
        assert!(Sound { codec: "opus".into(), rate: 48000, channels: 1 }.playable());
        assert!(!Sound { codec: "opus".into(), rate: 44100, channels: 1 }.playable(), "Opus takes no 44.1 kHz");
        assert!(!Sound { codec: "pcm".into(), rate: 48000, channels: 1 }.playable());
    }
}
