//! The fixture's calls (VEL-109): a live one in "VEL-29 shell" on mac-m4 (James Briggs and @velocity in it, @vel29-reply
//! asked in and finishing a run), and an ended one in "Spike results". Its node takes a call at once and this device's
//! pane attaches at once, so every act shows its end straight away: what's asked of core goes in `acts` as the live
//! board would send it ("StartCall thr_1 mem_20805", "JoinCall call_3"), and with `refuse_writes` each is turned down
//! instead, its line ("Couldn't join the call: …") in `take_refused`. The call pane's feed is a [`ScriptedFeed`].

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::call_room::{CallFeed, ScriptedFeed};
use crate::calls::{self, Call, CallStore, Start};
use crate::writes::Back;
use crate::{Board, FixtureBoard, from, iso, pb, unix_now};

/// the fixture's live call, and its thread ("VEL-29 shell")
pub const LIVE_CALL: &str = "call_3";
pub const LIVE_THREAD: &str = "thr_30001";
/// an ended one (14 min, ended by James Briggs), and its thread ("Spike results")
pub const ENDED_CALL: &str = "call_2";
pub const ENDED_THREAD: &str = "thr_30002";
/// the busy agent in the live call (@vel29-reply, finishing a run in "Spike results")
pub const BUSY_AGENT: &str = "mem_21026";
/// dd-calls-start: each call's card, its post (Call.post): the live one's is in "VEL-29 shell", between its posts;
/// the ended one's isn't in "Spike results" (its tests move between posts by place), so a test puts it there
pub const LIVE_CARD: &str = "post_50100";
pub const ENDED_CARD: &str = "post_50101";

/// you, as the fixture's members have you
const ME: &str = "mem_2";

pub struct CallsFixture {
    pub store: CallStore,
    /// the next call's number, and the next share's
    next: u64,
    next_share: u32,
    /// each joined call's pane, by call id
    feeds: HashMap<String, Arc<ScriptedFeed>>,
}

impl Default for CallsFixture {
    fn default() -> CallsFixture {
        CallsFixture::new(unix_now())
    }
}

fn who(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name})
}

fn mem(id: &str, name: &str, agent: bool, at: i64) -> Value {
    json!({"member": who(id, name), "agent": agent, "joinedAt": iso(at)})
}

impl CallsFixture {
    /// The fixture's two calls, as core would list them at `now`.
    pub fn new(now: i64) -> CallsFixture {
        let mut store = CallStore::new(ME);
        let started = now - 372;
        store.take(from(json!({
            "id": LIVE_CALL, "thread": {"id": LIVE_THREAD}, "machine": {"id": "machine_1", "name": "mac-m4"}, "state": "STATE_LIVE",
            "startedBy": who("mem_3", "james-briggs"), "startedAt": iso(started),
            "members": [mem("mem_3", "james-briggs", false, started), mem("mem_20805", "velocity", true, started + 4)],
            "joined": [who("mem_3", "james-briggs"), who("mem_20805", "velocity")],
            "agents": [who("mem_20805", "velocity"), who(BUSY_AGENT, "vel29-reply")], "post": {"id": LIVE_CARD},
            "waiting": [{"agent": who(BUSY_AGENT, "vel29-reply"), "run": {"id": "run_77"}, "thread": {"id": ENDED_THREAD}, "since": iso(started)}],
        })));
        let ended = now - 7_200;
        store.take(from(json!({
            "id": ENDED_CALL, "thread": {"id": ENDED_THREAD}, "machine": {"id": "machine_1", "name": "mac-m4"}, "state": "STATE_ENDED",
            "startedBy": who("mem_3", "james-briggs"), "startedAt": iso(ended), "endedAt": iso(ended + 850),
            "endReason": "END_REASON_ENDED", "endedBy": who("mem_3", "james-briggs"),
            "joined": [who("mem_3", "james-briggs"), who("mem_21", "vel23")], "agents": [who("mem_21", "vel23")], "post": {"id": ENDED_CARD},
        })));
        CallsFixture { store, next: 4, next_share: 1, feeds: HashMap::new() }
    }

    /// A joined call's pane (what a test or keys-smoke sends events to).
    pub fn feed(&self, call: &str) -> Option<Arc<ScriptedFeed>> {
        self.feeds.get(call).cloned()
    }
}

impl FixtureBoard {
    fn handle_of(&self, id: &str) -> String {
        self.members.iter().find(|m| m.id == id).map(|m| m.handle.clone()).unwrap_or_else(|| id.to_string())
    }

    fn is_agent_id(&self, id: &str) -> bool {
        self.members.iter().any(|m| m.id == id && m.kind == pb::member::Kind::KIND_AGENT)
    }

    /// Turned down, as core would: asked, nothing changed, and the line waits in `take_refused`.
    fn call_refused(&mut self, act: String, line: &str) -> bool {
        if self.writes.refuse.is_none() {
            return false;
        }
        self.answer(act, Some(Back::Request), line);
        self.changes += 1;
        true
    }

    fn call_act(&mut self, act: String) {
        self.answer(act, None, "");
        self.changes += 1;
    }

    /// This device's pane attached: you're a member (members come from the node), and its feed hears who's in.
    fn attach(&mut self, mut call: Call) -> Call {
        let now = unix_now();
        if calls::member(&call, ME).is_none() {
            call.members.push(from(mem(ME, &self.me(), false, now)));
        }
        if !call.joined.iter().any(|m| m.id == ME) {
            call.joined.push(from(who(ME, &self.me())));
        }
        let members: Vec<Value> = call
            .members
            .iter()
            .map(|m| json!({"handle": self.handle_of(calls::member_id(m)), "role": if m.agent { "agent" } else { "person" }}))
            .collect();
        let mut events = vec![json!({"kind": "members", "members": members})];
        if call.id == LIVE_CALL {
            events.push(json!({"kind": "caption", "id": "cap_1", "handle": "velocity", "text": "The Air's run is green: 1612 pass.", "final": true}));
            events.push(json!({"kind": "block", "handle": "velocity", "block": {"id": "blk_1", "text": {"markdown": "**Round-u** eef859fc · 1612 pass, 0 fail"}}}));
        }
        let since = call.started_at.as_option().map(|t| t.seconds).unwrap_or(now);
        self.calls.feeds.insert(call.id.clone(), ScriptedFeed::new(since, &events));
        call
    }

    fn leave_elsewhere(&mut self, next: calls::Next) {
        if let Some(was) = next.leave {
            self.left(&was);
        }
    }

    /// LeaveCall for `id`, as core would answer it: you're out; with no person left, it ends (EMPTY).
    fn left(&mut self, id: &str) {
        self.call_act(format!("LeaveCall {id}"));
        if let Some(f) = self.calls.feeds.remove(id) {
            f.close();
        }
        let Some(mut c) = self.calls.store.call(id).cloned() else { return };
        c.members.retain(|m| calls::member_id(m) != ME);
        if !c.members.iter().any(|m| !m.agent) {
            c.members.clear();
            c.state = pb::call::State::STATE_ENDED.into();
            c.end_reason = pb::call::EndReason::END_REASON_EMPTY.into();
            c.ended_at = from::<buffa_types::google::protobuf::Timestamp>(json!(iso(unix_now()))).into();
        }
        self.calls.store.take(c);
    }

    pub(crate) fn fixture_start_call(&mut self, thread: &str, agents: &[String]) -> Result<(), String> {
        if !self.threads.iter().any(|(_, t)| t.id == thread) {
            return Err("That thread isn't on this board".into());
        }
        if agents.len() > 8 {
            return Err("A call takes at most 8 agents.".into());
        }
        match self.calls.store.start_plan(thread) {
            Start::Open(_) => {
                self.calls.store.open();
                self.changes += 1;
                Ok(())
            }
            Start::Join(id) => self.fixture_join_call(&id),
            Start::Start => {
                let act = format!("StartCall {thread} {}", agents.join(",")).trim_end().to_string();
                if self.call_refused(act.clone(), "Couldn't start the call") {
                    return Ok(());
                }
                self.call_act(act);
                let id = format!("call_{}", self.calls.next);
                self.calls.next += 1;
                let now = unix_now();
                let asked: Vec<Value> = agents.iter().map(|a| who(a, &self.handle_of(a))).collect();
                // the node takes it at once, and the agents asked join with it
                let members: Vec<Value> = agents.iter().map(|a| mem(a, &self.handle_of(a), self.is_agent_id(a), now)).collect();
                let call: Call = from(json!({
                    "id": id, "thread": {"id": thread}, "machine": {"id": "machine_1", "name": "mac-m4"}, "state": "STATE_LIVE",
                    "startedBy": who(ME, &self.me()), "startedAt": iso(now), "members": members, "joined": asked.clone(), "agents": asked,
                }));
                let next = self.calls.store.started(call.clone());
                let join = next.join.clone();
                self.leave_elsewhere(next);
                if join.is_some() {
                    self.call_act(format!("JoinCall {id}"));
                    let attached = self.attach(call);
                    self.calls.store.joined_started(attached);
                }
                Ok(())
            }
        }
    }

    pub(crate) fn fixture_join_call(&mut self, id: &str) -> Result<(), String> {
        let Some(call) = self.calls.store.call(id).cloned() else { return Err("That call isn't on this board".into()) };
        if !calls::is_live(&call) {
            return Err(calls::ENDED_ALREADY.into());
        }
        if self.calls.store.mine().is_some_and(|m| m.id == id) {
            self.calls.store.open();
            self.changes += 1;
            return Ok(());
        }
        let act = format!("JoinCall {id}");
        if self.call_refused(act.clone(), "Couldn't join the call") {
            return Ok(());
        }
        self.call_act(act);
        let attached = self.attach(call);
        let next = self.calls.store.joined_call(attached);
        self.leave_elsewhere(next);
        Ok(())
    }

    pub(crate) fn fixture_leave_call(&mut self) {
        if let Some(id) = self.calls.store.leave() {
            self.left(&id);
        }
    }

    pub(crate) fn fixture_update_me(&mut self, muted: Option<bool>, hand: Option<bool>) {
        let Some(id) = self.calls.store.mine().map(|m| m.id.clone()) else { return };
        let mut act = format!("UpdateCallMember {id}");
        if let Some(on) = muted {
            act.push_str(&format!(" muted={on}"));
        }
        if let Some(up) = hand {
            act.push_str(&format!(" hand={up}"));
        }
        if self.call_refused(act.clone(), "Couldn't change that in the call") {
            return;
        }
        self.calls.store.update_me(muted, hand);
        self.call_act(act);
    }

    pub(crate) fn fixture_invite(&mut self, agents: &[String], force: bool) -> Result<(), String> {
        let Some(mut call) = self.calls.store.mine().cloned() else { return Err(calls::NOT_IN_CALL.into()) };
        if agents.is_empty() {
            return Ok(());
        }
        let act = format!("InviteCall {} {}{}", call.id, agents.join(","), if force { " force" } else { "" });
        if self.call_refused(act.clone(), "Couldn't invite them") {
            return Ok(());
        }
        self.call_act(act);
        let now = unix_now();
        let busy: Vec<String> = calls::busy(&call).iter().map(|w| calls::wait_agent(w).to_string()).collect();
        for a in agents {
            if !call.agents.iter().any(|m| &m.id == a) {
                call.agents.push(from(who(a, &self.handle_of(a))));
            }
            // one that isn't finishing a run joins at once; a busy one waits for its run (forced: stopping)
            if !busy.contains(a) && calls::member(&call, a).is_none() {
                call.members.push(from(mem(a, &self.handle_of(a), true, now)));
                call.joined.push(from(who(a, &self.handle_of(a))));
                if let Some(f) = self.calls.feeds.get(&call.id) {
                    f.push(&json!({"kind": "joined", "handle": self.handle_of(a), "role": "agent"}));
                }
            }
        }
        self.calls.store.invited(call, agents, force);
        Ok(())
    }

    /// A busy agent's run ended (a test's): it joins this device's call, as core's next `call.updated` would say.
    pub fn fixture_run_ended(&mut self, agent: &str) {
        let Some(mut call) = self.calls.store.mine().cloned() else { return };
        call.waiting.retain(|w| calls::wait_agent(w) != agent);
        if calls::member(&call, agent).is_none() {
            call.members.push(from(mem(agent, &self.handle_of(agent), true, unix_now())));
        }
        if let Some(f) = self.calls.feeds.get(&call.id) {
            f.push(&json!({"kind": "joined", "handle": self.handle_of(agent), "role": "agent"}));
        }
        self.calls.store.take(call);
        self.changes += 1;
    }

    pub(crate) fn fixture_show(&mut self, blocks: Vec<pb::Block>, text: Option<&str>) -> Result<(), String> {
        let Some(id) = self.calls.store.mine().map(|m| m.id.clone()) else { return Err(calls::NOT_IN_CALL.into()) };
        if blocks.is_empty() {
            return Err("There's nothing to show.".into());
        }
        let act = format!("ShowCall {id} {} block{}{}", blocks.len(), if blocks.len() == 1 { "" } else { "s" }, if text.is_some() { " with words" } else { "" });
        if self.call_refused(act.clone(), "Couldn't show it in the call") {
            return Ok(());
        }
        self.call_act(act);
        if let (Some(f), Ok(mut block)) = (self.calls.feeds.get(&id), serde_json::to_value(&blocks[0])) {
            block["id"] = json!(format!("shown_{}", self.writes.acts.len()));
            f.push(&json!({"kind": "block", "handle": self.me(), "block": block}));
        }
        self.calls.store.say("Shown in the call");
        Ok(())
    }

    pub(crate) fn fixture_end_call(&mut self) -> Result<(), String> {
        let Some(mut call) = self.calls.store.mine().cloned() else { return Err(calls::NOT_IN_CALL.into()) };
        let act = format!("EndCall {}", call.id);
        if self.call_refused(act.clone(), "Couldn't end the call") {
            return Ok(());
        }
        self.call_act(act);
        if let Some(f) = self.calls.feeds.remove(&call.id) {
            f.push(&json!({"kind": "ended", "reason": "ended", "by": self.me()}));
            f.close();
        }
        call.members.clear();
        call.waiting.clear();
        call.state = pb::call::State::STATE_ENDED.into();
        call.end_reason = pb::call::EndReason::END_REASON_ENDED.into();
        call.ended_by = from::<pb::MemberRef>(who(ME, &self.me())).into();
        call.ended_at = from::<buffa_types::google::protobuf::Timestamp>(json!(iso(unix_now()))).into();
        self.calls.store.take(call);
        Ok(())
    }

    /// StartCallShare for a screen or the camera: the node has its first frame at once, so it's on the stage (its
    /// `share {on: true}`); a screen or camera of yours shared already stops first.
    pub(crate) fn fixture_share(&mut self, kind: pb::call_share::Kind, title: &str) -> Result<(), String> {
        let Some(call) = self.calls.store.mine().cloned().filter(|c| calls::phase(c) == calls::Phase::Live) else { return Err(calls::NOT_IN_CALL.into()) };
        if let Some(same) = self.calls.store.same_kind(kind).map(|s| s.id.clone()) {
            self.fixture_stop_share(&same);
        }
        // as core has it now, that one gone
        let call = self.calls.store.mine().cloned().unwrap_or(call);
        let word = match kind {
            pb::call_share::Kind::KIND_CAMERA => "camera",
            pb::call_share::Kind::KIND_SCREEN => "screen",
            _ => "pane",
        };
        let act = format!("StartCallShare {} {word} {title}", call.id);
        if self.call_refused(act.clone(), "Couldn't share it in the call") {
            return Ok(());
        }
        self.call_act(act);
        let no = self.calls.next_share;
        self.calls.next_share += 1;
        let now = iso(unix_now());
        let kind_json = match kind {
            pb::call_share::Kind::KIND_CAMERA => "KIND_CAMERA",
            pb::call_share::Kind::KIND_SCREEN => "KIND_SCREEN",
            _ => "KIND_PANE",
        };
        let share: pb::CallShare = from(json!({"id": format!("share_{no}"), "no": no, "member": who(ME, &self.me()), "kind": kind_json,
                                               "title": calls::share_title(title, kind), "startedAt": now, "liveAt": now}));
        let mut c = call;
        c.shares.push(share.clone());
        self.calls.store.shared(share.clone(), &c.id);
        if let Some(f) = self.calls.feeds.get(&c.id) {
            f.push(&json!({"kind": "share", "id": share.id, "no": no, "handle": self.me(), "share": word, "title": share.title, "on": true}));
        }
        self.calls.store.take(c);
        Ok(())
    }

    /// StopCallShare: off here at once, and off the stage.
    pub(crate) fn fixture_stop_share(&mut self, share: &str) {
        let Some(gone) = self.calls.store.unshare(share) else { return };
        let Some(mut c) = self.calls.store.mine().cloned() else { return };
        self.call_act(format!("StopCallShare {} {share}", c.id));
        c.shares.retain(|s| s.id != share);
        if let Some(f) = self.calls.feeds.get(&c.id) {
            f.end_share(gone.no as u16);
            f.push(&json!({"kind": "share", "id": share, "handle": self.me(), "on": false}));
        }
        self.calls.store.take(c);
    }

    pub(crate) fn fixture_call_feed(&self, call: &str) -> Option<Arc<dyn CallFeed>> {
        if !self.calls.store.may_open(call) {
            return None;
        }
        self.calls.feeds.get(call).map(|f| f.clone() as Arc<dyn CallFeed>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> FixtureBoard {
        FixtureBoard::new()
    }

    fn store(b: &FixtureBoard) -> CallStore {
        b.calls().expect("the fixture has calls")
    }

    #[test]
    fn the_fixture_has_a_live_call_with_a_busy_agent_and_an_ended_one() {
        let b = board();
        let s = store(&b);
        let live = s.live(LIVE_THREAD).expect("a live call in VEL-29 shell");
        assert_eq!((live.id.as_str(), calls::machine_of(live)), (LIVE_CALL, "mac-m4"));
        assert_eq!(calls::busy(live).iter().map(|w| calls::wait_agent(w)).collect::<Vec<_>>(), [BUSY_AGENT]);
        assert!(calls::length(live, unix_now()).is_some_and(|s| s >= 372));
        let ended = s.call(ENDED_CALL).unwrap();
        assert_eq!(calls::phase(ended), calls::Phase::Ended);
        assert_eq!(calls::spoken(calls::length(ended, 0).unwrap()), "14 min");
        assert!(s.mine().is_none(), "this device is in none");
        assert!(b.call_feed(LIVE_CALL).is_none(), "not joined here: no pane");
    }

    #[test]
    fn joining_the_live_call_attaches_you_brings_its_panel_forward_and_gives_its_pane() {
        let mut b = board();
        assert_eq!(store(&b).toggle(Some(LIVE_THREAD)), Some(calls::Toggle::Join(LIVE_CALL.into())));
        b.join_call(LIVE_CALL).unwrap();
        assert_eq!(b.acts(), [format!("JoinCall {LIVE_CALL}")]);
        let s = store(&b);
        assert!(s.my_member().is_some(), "attached: you're a member");
        assert!(s.may_open(LIVE_CALL));
        assert_eq!(b.take_call_open().as_deref(), Some(LIVE_CALL));
        assert_eq!(b.take_call_open(), None, "once");
        let feed = b.call_feed(LIVE_CALL).expect("its pane");
        let now = feed.now();
        assert_eq!(now.room.members().iter().map(|m| m.handle.as_str()).collect::<Vec<_>>(), ["james-briggs", "velocity", "james"]);
        assert_eq!(now.room.shown().len(), 1, "what velocity shows");
        // ⇧⌘H again, or Join from the card: it comes forward, nothing asked
        b.join_call(LIVE_CALL).unwrap();
        assert_eq!(b.acts().len(), 1);
        assert_eq!(b.take_call_open().as_deref(), Some(LIVE_CALL));
        assert_eq!(b.join_call(ENDED_CALL), Err(calls::ENDED_ALREADY.into()));
    }

    #[test]
    fn mute_hand_invite_and_force_go_to_core_as_swift_sends_them() {
        let mut b = board();
        b.join_call(LIVE_CALL).unwrap();
        b.set_call_muted(true);
        b.set_call_hand(true);
        let me = store(&b).my_member().cloned().unwrap();
        assert!(me.muted && me.hand);
        b.invite_to_call(&["mem_22".into()], false).unwrap();
        assert!(calls::member(store(&b).mine().unwrap(), "mem_22").is_some(), "airlane joins at once");
        b.invite_to_call(&[BUSY_AGENT.into()], true).unwrap();
        assert!(store(&b).forced().contains(BUSY_AGENT), "stopping its run");
        assert_eq!(
            b.acts()[1..],
            [
                format!("UpdateCallMember {LIVE_CALL} muted=true"),
                format!("UpdateCallMember {LIVE_CALL} hand=true"),
                format!("InviteCall {LIVE_CALL} mem_22"),
                format!("InviteCall {LIVE_CALL} {BUSY_AGENT} force"),
            ]
        );
        b.fixture_run_ended(BUSY_AGENT);
        let s = store(&b);
        assert!(s.forced().is_empty() && calls::busy(s.mine().unwrap()).is_empty(), "in now");
        assert_eq!(b.call_feed(LIVE_CALL).unwrap().now().room.members().last().map(|m| m.handle.clone()).as_deref(), Some("vel29-reply"));
    }

    #[test]
    fn starting_a_call_joins_it_and_leaves_the_one_you_were_in() {
        let mut b = board();
        b.join_call(LIVE_CALL).unwrap();
        b.take_call_open();
        b.start_call("thr_31003", &["mem_20805".into()]).unwrap();
        let s = store(&b);
        let mine = s.mine().unwrap();
        assert_eq!((calls::thread_of(mine), calls::phase(mine)), ("thr_31003", calls::Phase::Live));
        assert!(calls::member(mine, "mem_20805").is_some_and(|m| m.agent) && s.my_member().is_some());
        assert_eq!(b.acts(), [format!("JoinCall {LIVE_CALL}"), "StartCall thr_31003 mem_20805".into(), format!("LeaveCall {LIVE_CALL}"), format!("JoinCall {}", mine.id)]);
        assert_eq!(b.take_call_open().as_deref(), Some(mine.id.as_str()));
        assert!(s.live(LIVE_THREAD).is_some(), "James Briggs is still in the other");
        // Start a Call… in a thread with a live call joins it; in your own call's, it comes forward
        let id = mine.id.clone();
        b.start_call("thr_31003", &[]).unwrap();
        assert_eq!(b.take_call_open(), Some(id.clone()));
        assert_eq!(b.acts().len(), 4, "nothing asked");
        assert_eq!(b.start_call("thr_nowhere", &[]), Err("That thread isn't on this board".into()));
        // just you, in a thread of your own: you leave, nobody's left, it ends
        b.leave_call();
        let s = store(&b);
        assert!(s.mine().is_none() && s.live("thr_31003").is_none());
        assert_eq!(s.call(&id).map(|c| c.end_reason.as_known()), Some(Some(pb::call::EndReason::END_REASON_EMPTY)));
    }

    #[test]
    fn show_in_call_and_end_for_everyone() {
        let mut b = board();
        let post = b.posts("thr_30003")[0].clone();
        assert_eq!(b.show_in_call(calls::show::post(&post), None), Err(calls::NOT_IN_CALL.into()));
        b.join_call(LIVE_CALL).unwrap();
        b.show_in_call(calls::show::post(&post), None).unwrap();
        assert_eq!(b.take_call_notice().as_deref(), Some("Shown in the call"));
        let feed = b.call_feed(LIVE_CALL).unwrap();
        assert_eq!(feed.now().room.shown().last().and_then(|s| s.handle.clone()).as_deref(), Some("james"), "under your face");
        b.end_call().unwrap();
        assert_eq!(feed.now().room.ended().and_then(|e| e.by.clone()).as_deref(), Some("james"));
        let s = store(&b);
        assert!(s.mine().is_none() && s.live(LIVE_THREAD).is_none());
        let name = |m: &pb::MemberRef| m.name.clone();
        let agent = |_: &pb::MemberRef| false;
        assert_eq!(calls::ended_words(s.call(LIVE_CALL).unwrap(), ME, &name, &agent), "ended by you");
        assert_eq!(b.end_call(), Err(calls::NOT_IN_CALL.into()));
    }

    #[test]
    fn sharing_puts_it_on_the_stage_and_a_second_screen_replaces_the_first() {
        let mut b = board();
        assert_eq!(b.share_screen(), Err(calls::NOT_IN_CALL.into()));
        b.join_call(LIVE_CALL).unwrap();
        b.share_screen().unwrap();
        b.share_camera().unwrap();
        assert_eq!(calls::sharing_words(store(&b).my_shares()), "Sharing Display 1 and FaceTime HD Camera");
        let feed = b.call_feed(LIVE_CALL).unwrap();
        assert_eq!(feed.now().room.shares().iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Display 1", "FaceTime HD Camera"]);
        b.share_screen().unwrap();
        let s = store(&b);
        assert_eq!(s.my_shares().iter().map(|s| s.no).collect::<Vec<_>>(), [2, 3], "the first screen stopped, a new one on");
        b.stop_sharing();
        assert!(store(&b).my_shares().is_empty() && feed.now().room.shares().is_empty());
        let acts: Vec<&String> = b.acts().iter().filter(|a| a.contains("CallShare")).collect();
        assert_eq!(acts.len(), 6, "{acts:?}");
        assert!(acts[0].starts_with("StartCallShare call_3 screen Display 1") && acts[2].starts_with("StopCallShare call_3 share_1"));
    }

    #[test]
    fn each_act_core_turns_down_changes_nothing_and_says_why() {
        let mut b = board();
        b.refuse_writes(Some("not in this thread"));
        b.join_call(LIVE_CALL).unwrap();
        assert!(store(&b).mine().is_none());
        assert_eq!(b.take_refused(), ["Couldn't join the call: not in this thread"]);
        b.start_call("thr_31003", &[]).unwrap();
        assert!(store(&b).live("thr_31003").is_none());
        assert_eq!(b.take_refused(), ["Couldn't start the call: not in this thread"]);
        b.refuse_writes(None);
        b.join_call(LIVE_CALL).unwrap();
        b.refuse_writes(Some("the call has ended"));
        b.set_call_muted(true);
        assert!(!store(&b).my_member().unwrap().muted, "as it was");
        assert_eq!(b.take_refused(), ["Couldn't change that in the call: the call has ended"]);
    }
}
