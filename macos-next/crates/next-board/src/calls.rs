//! Calls (VEL-109; docs/dev/calls.md): what this app knows of them, as the Swift app's CallStore keeps it
//! (ios/MessageBoard/Support/Calls.swift): the live (or starting) call in each thread, the one this device is in, and the
//! ended ones it has seen, for their cards. Kept as core says, from each answer's Call and the `call.started`,
//! `call.updated` and `call.ended` events (each carries the Call). The calls are the API's own (`pb::Call`); the words
//! are Swift's (CallCard.swift's `CallWords`, CallStart.swift's `CallButtonState` and `CallToggle`).
//!
//! The store asks nothing of core itself: the Board around it (the fixture's at once, the live one's on its writer)
//! asks, then hands each answer back (`started`, `joined`, `take`…), and the store says what to ask next ([`Next`]).
//! Only a call this device started or joined in this run opens a call pane here ([`CallStore::may_open`]): a call panel
//! a saved layout brings back joins nothing by itself, so no mic goes on unasked (loupe, 17032 [20398]).

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::pb;

/// A call, as core has it (calls.proto's Call).
pub type Call = pb::Call;

/// ⇧⌘H on a board that has no calls (CallToggle.run's notice)
pub const NOT_ON_BOARD: &str = "Calls aren't on this board yet";
/// an act that needs this device's call, with none (CallProblem.notInCall; Show in Call's notice)
pub const NOT_IN_CALL: &str = "You're not in a call";
/// a call to join that has ended meanwhile
pub const ENDED_ALREADY: &str = "That call has ended";
/// a board, or a build, that can't share a screen or a camera in a call yet
pub const SHARE_NOT_HERE: &str = "Sharing in calls isn't on this board yet.";

/// Starting until its node takes it (ended with ERROR if none does in 30 s), then live, then ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Live,
    Ended,
}

/// Its phase. A call whose state core didn't say is ended once it has an end (a reason or a time), else live, as
/// Swift's `CallState(_:)` reads one.
pub fn phase(c: &Call) -> Phase {
    match c.state.as_known() {
        Some(pb::call::State::STATE_STARTING) => Phase::Starting,
        Some(pb::call::State::STATE_LIVE) => Phase::Live,
        Some(pb::call::State::STATE_ENDED) => Phase::Ended,
        _ if c.end_reason != pb::call::EndReason::END_REASON_UNSPECIFIED || c.ended_at.as_option().is_some() => Phase::Ended,
        _ => Phase::Live,
    }
}

/// not ended: starting or live
pub fn is_live(c: &Call) -> bool {
    phase(c) != Phase::Ended
}

/// its thread's id (`ch_N`)
pub fn thread_of(c: &Call) -> &str {
    c.channel.as_option().map(|t| t.id.as_str()).unwrap_or("")
}

/// the machine that hosts it, by name (its id where core gave no name)
pub fn machine_of(c: &Call) -> &str {
    c.machine.as_option().map(|m| if m.name.is_empty() { m.id.as_str() } else { m.name.as_str() }).unwrap_or("")
}

fn id_of(r: &pb::MemberRef) -> &str {
    r.id.as_str()
}

/// who a member is (`mem_N`)
pub fn member_id(m: &pb::CallMember) -> &str {
    m.member.as_option().map(id_of).unwrap_or("")
}

/// someone who's in it now, by member id
pub fn member<'a>(c: &'a Call, id: &str) -> Option<&'a pb::CallMember> {
    if id.is_empty() {
        return None;
    }
    c.members.iter().find(|m| member_id(m) == id)
}

/// the people in it now, in the order core lists them
pub fn people_in(c: &Call) -> Vec<&pb::CallMember> {
    c.members.iter().filter(|m| !m.agent).collect()
}

/// the agents in it now
pub fn agents_in(c: &Call) -> Vec<&pb::CallMember> {
    c.members.iter().filter(|m| m.agent).collect()
}

/// who an agent asked in that's finishing a run is (`mem_N`)
pub fn wait_agent(w: &pb::CallWait) -> &str {
    w.agent.as_option().map(id_of).unwrap_or("")
}

/// The agents busy finishing a run, not in it yet (VOICE-40): core stops listing one as it joins, and a face the node
/// already has wins. None once it has ended.
pub fn busy(c: &Call) -> Vec<&pb::CallWait> {
    if !is_live(c) {
        return vec![];
    }
    c.waiting.iter().filter(|w| member(c, wait_agent(w)).is_none()).collect()
}

/// How long it went on, or has so far, in whole seconds; None before core says when it started.
pub fn length(c: &Call, now: i64) -> Option<i64> {
    let start = c.started_at.as_option()?.seconds;
    let end = c.ended_at.as_option().map(|t| t.seconds).unwrap_or(now);
    Some((end - start).max(0))
}

/// "0:42", "6:12", "1:02:40": a live call's clock (CallLook.length, CallFeed.clock)
pub fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// "40 s", "14 min", "1 h", "1 h 2 min": an ended call's length on its card ("14:02" would read as a time of day)
pub fn spoken(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 {
        return format!("{s} s");
    }
    let m = (s + 30) / 60;
    if m < 60 {
        format!("{m} min")
    } else if m % 60 == 0 {
        format!("{} h", m / 60)
    } else {
        format!("{} h {} min", m / 60, m % 60)
    }
}

/// "James", "James and Loupe", "James, Loupe and Cairn"
pub fn names(each: &[String]) -> String {
    match each {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why it ended, as its card says it (CallWords.ended): its machine by name, so a call that died with it says which
/// (VOICE-48). `name` says a member as the board names them ("You" for you); `is_agent` says whether one is an agent.
pub fn ended_words(c: &Call, me: &str, name: &dyn Fn(&pb::MemberRef) -> String, is_agent: &dyn Fn(&pb::MemberRef) -> bool) -> String {
    let machine = match machine_of(c) {
        "" => "its machine",
        m => m,
    };
    match c.end_reason.as_known() {
        Some(pb::call::EndReason::END_REASON_ENDED) => match c.ended_by.as_option() {
            Some(by) if !me.is_empty() && by.id == me => "ended by you".into(),
            Some(by) => format!("ended by {}", name(by)),
            None => "ended".into(),
        },
        // an agent's call nobody came to (VOICE-25)
        Some(pb::call::EndReason::END_REASON_EMPTY) => {
            if c.joined.iter().any(|m| !is_agent(m)) { "everyone left".into() } else { "nobody joined".into() }
        }
        Some(pb::call::EndReason::END_REASON_ERROR) => {
            if c.joined.is_empty() { format!("couldn't start on {machine}") } else { format!("stopped: {machine} couldn't keep it") }
        }
        Some(pb::call::EndReason::END_REASON_SHUTDOWN) => format!("{machine} went offline"),
        _ => "ended".into(),
    }
}

/// A busy agent's line under its face and in the invite picker (CallWords.busy): "Busy: finishing a run in #pm-voice";
/// once Force Invite went from here, "Stopping its run to join"; its run just ended (core lists it with no run),
/// "Joining". `place` is the run's thread's channel as a reader says it ("#pm-voice", "a DM").
pub fn busy_words(w: &pb::CallWait, stopping: bool, place: Option<&str>) -> String {
    if w.run.as_option().is_none() {
        return "Joining".into();
    }
    if stopping {
        return "Stopping its run to join".into();
    }
    match place {
        Some(p) => format!("Busy: finishing a run in {p}"),
        None => "Busy: finishing a run".into(),
    }
}

/// a share's title when its source gives none (CallShare.Kind.fallback)
pub fn share_fallback(kind: pb::call_share::Kind) -> &'static str {
    match kind {
        pb::call_share::Kind::KIND_CAMERA => "Camera",
        pb::call_share::Kind::KIND_SCREEN => "Screen",
        _ => "Video",
    }
}

/// a share's title as StartCallShare takes it: trimmed, at most 80 characters, its kind's word when there's none
pub fn share_title(title: &str, kind: pb::call_share::Kind) -> String {
    let t: String = title.trim().chars().take(80).collect();
    if t.is_empty() { share_fallback(kind).to_string() } else { t }
}

/// The Sharing pill's words (CallSharingPill.words): "Sharing Display 1", "Sharing Display 1 and MacBook Pro Camera";
/// none with nothing shared.
pub fn sharing_words(shares: &[pb::CallShare]) -> String {
    if shares.is_empty() {
        return String::new();
    }
    let titles: Vec<String> = shares.iter().map(|s| s.title.clone()).collect();
    format!("Sharing {}", names(&titles))
}

/// What the board asks core next, as an answer leaves it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Next {
    /// JoinCall for this call (the one this device started, now its node has taken it)
    pub join: Option<String>,
    /// LeaveCall for this one (the call this device was in elsewhere, given up for a new one)
    pub leave: Option<String>,
}

/// What Start a Call… asks of core, by what this device knows: its own call's here (bring it forward), the thread's
/// live one (join it), or none (start one with the agents picked).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    Open(String),
    Join(String),
    Start,
}

/// ⇧⌘H, the Thread menu's item and the Call button (CallToggle.run): leave the call you're in (the key and the menu
/// only); else join the thread's live one; else pick who to bring in and start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Toggle {
    Leave(String),
    Join(String),
    Pick,
}

/// A thread's Call button, by what this device knows (CallButtonState).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Button {
    /// no call here: pick who to bring in, then start
    Start,
    /// a live call here you're not in
    Join(String),
    /// you're in the call here: open it
    Open(String),
}

impl Button {
    /// "Call", "Join"; yours says how long it's gone on ("In the Call · 6:12"), or "Starting…"
    pub fn title(&self, store: &CallStore, now: i64) -> String {
        match self {
            Button::Start => "Call".into(),
            Button::Join(_) => "Join".into(),
            Button::Open(id) => match store.call(id) {
                Some(c) if phase(c) == Phase::Starting => "Starting…".into(),
                Some(c) => match length(c, now) {
                    Some(s) => format!("In the Call · {}", clock(s)),
                    None => "In the Call".into(),
                },
                None => "In the Call".into(),
            },
        }
    }

    /// its tooltip, with the key
    pub fn help(&self) -> &'static str {
        match self {
            Button::Start => "Start a call here, with the agents you pick (⇧⌘H)",
            Button::Join(_) => "Join this channel's call (⇧⌘H)",
            Button::Open(_) => "Open the call (⌥⌘3)",
        }
    }
}

/// The calls this app knows (Swift's CallStore, without its network).
#[derive(Clone, Debug, Default)]
pub struct CallStore {
    /// who's signed in (`mem_N`): their own member's mute and hand
    me: String,
    /// the live (or starting) call in each thread, by thread id
    live: HashMap<String, Call>,
    /// calls that ended while this app watched, by id: a card shows how long, who was in, the transcript
    ended: HashMap<String, Call>,
    /// this device's call: started or joined here, not left, not ended. Its own member comes only once its pane has
    /// attached (members come from the node), so this is what says you're in it here.
    mine: Option<Call>,
    /// the calls this device started or joined in this run: only these open a call pane here
    joined_here: HashSet<String>,
    /// the calls asked of core by id (GetCall for a card), so a thread's old cards ask once each
    asked: HashSet<String>,
    /// the busy agents Force Invite was sent for from here, in this device's call: each says its run's stopping until
    /// it joins (core lists it as waiting till then)
    forced: BTreeSet<String>,
    /// this device's call's panel should come forward (Swift's `open()`), taken once by the app
    open: Option<String>,
    /// a line to show once ("Shown in the call"), taken once by the app
    notice: Option<String>,
    /// what this device shares in its call now, in the order each started (the Sharing pill's; call-video.md). A
    /// share's source (the camera, the screen) stops once its share isn't here any more.
    my_shares: Vec<pb::CallShare>,
    /// the shares of this device's call core has said were live: one of yours it stops listing has ended
    shares_seen: HashSet<String>,
    /// moves with every change, so the screens draw again
    changes: u64,
}

impl CallStore {
    /// An empty store for `me` (`mem_N`).
    pub fn new(me: &str) -> CallStore {
        CallStore { me: me.to_string(), ..Default::default() }
    }

    /// Another board signed in to: nothing of the last one's stays.
    pub fn reset(&mut self, me: &str) {
        let changes = self.changes + 1;
        *self = CallStore::new(me);
        self.changes = changes;
    }

    pub fn me(&self) -> &str {
        &self.me
    }

    /// moves with every change
    pub fn version(&self) -> u64 {
        self.changes
    }

    // MARK: what's known

    /// The live (or starting) call in a thread, if there is one.
    pub fn live(&self, thread: &str) -> Option<&Call> {
        self.live.get(thread)
    }

    /// A call by id, live or ended, as last heard.
    pub fn call(&self, id: &str) -> Option<&Call> {
        if let Some(m) = self.mine.as_ref().filter(|m| m.id == id) {
            return Some(m);
        }
        self.live.values().find(|c| c.id == id).or_else(|| self.ended.get(id))
    }

    /// this device's call
    pub fn mine(&self) -> Option<&Call> {
        self.mine.as_ref()
    }

    /// Whether you're in a call, on this device or another of yours.
    pub fn in_call(&self) -> bool {
        self.mine.is_some() || self.live.values().any(|c| member(c, &self.me).is_some())
    }

    /// this person's own member in this device's call, once its pane has attached
    pub fn my_member(&self) -> Option<&pb::CallMember> {
        self.mine.as_ref().and_then(|c| member(c, &self.me))
    }

    /// Whether this device may open the call's pane now: it started or joined the call here, and its node has taken it
    /// (core refuses a pane for a call that isn't live).
    pub fn may_open(&self, id: &str) -> bool {
        self.joined_here.contains(id) && self.call(id).is_some_and(|c| phase(c) == Phase::Live)
    }

    /// the busy agents Force Invite went for from here, still on their way in
    pub fn forced(&self) -> &BTreeSet<String> {
        &self.forced
    }

    /// what this device shares in its call now, the first started first
    pub fn my_shares(&self) -> &[pb::CallShare] {
        &self.my_shares
    }

    /// whether a share of this device's is on still: its source sends while it is
    pub fn sharing(&self, share: &str) -> bool {
        self.my_shares.iter().any(|s| s.id == share)
    }

    /// StartCallShare's answer: one of yours, on, unless the call isn't this device's any more (it's stopped then).
    /// Whether it's kept.
    pub fn shared(&mut self, share: pb::CallShare, call: &str) -> bool {
        if !self.mine.as_ref().is_some_and(|m| m.id == call) {
            return false;
        }
        self.my_shares.retain(|s| s.id != share.id);
        self.my_shares.push(share);
        self.changes += 1;
        true
    }

    /// One of yours stops here, at once (Stop Sharing, its source failing, the node's `share {on: false}`): the share
    /// as it was, for StopCallShare. None: not one of yours.
    pub fn unshare(&mut self, share: &str) -> Option<pb::CallShare> {
        let i = self.my_shares.iter().position(|s| s.id == share)?;
        self.changes += 1;
        Some(self.my_shares.remove(i))
    }

    /// Every one of yours, at once.
    pub fn unshare_all(&mut self) -> Vec<pb::CallShare> {
        if !self.my_shares.is_empty() {
            self.changes += 1;
        }
        std::mem::take(&mut self.my_shares)
    }

    /// Yours of this kind, a camera or a screen (one of each a person, core's rule: a second pick replaces it). None
    /// for a pane's: up to 4 of those a call.
    pub fn same_kind(&self, kind: pb::call_share::Kind) -> Option<&pb::CallShare> {
        if kind == pb::call_share::Kind::KIND_PANE {
            return None;
        }
        self.my_shares.iter().find(|s| s.kind == kind)
    }

    /// Whether to ask core for a call by id (GetCall, for a card from before this run): once a run, unless known.
    /// One that fails is asked again next time (`unask`).
    pub fn ask(&mut self, id: &str) -> bool {
        self.call(id).is_none() && self.asked.insert(id.to_string())
    }

    pub fn unask(&mut self, id: &str) {
        self.asked.remove(id);
    }

    /// The call whose panel should come forward now (once).
    pub fn take_open(&mut self) -> Option<String> {
        self.open.take()
    }

    /// A line to show once.
    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    /// This device's call's panel, forward (Swift's `open()`), once its node has taken the call.
    pub fn open(&mut self) {
        if let Some(id) = self.mine.as_ref().filter(|m| phase(m) == Phase::Live).map(|m| m.id.clone()) {
            self.open = Some(id);
            self.changes += 1;
        }
    }

    pub fn say(&mut self, notice: &str) {
        self.notice = Some(notice.to_string());
        self.changes += 1;
    }

    /// What Start a Call… asks of core in a thread.
    pub fn start_plan(&self, thread: &str) -> Start {
        if let Some(m) = self.mine.as_ref().filter(|m| thread_of(m) == thread) {
            return Start::Open(m.id.clone());
        }
        match self.live(thread) {
            Some(c) => Start::Join(c.id.clone()),
            None => Start::Start,
        }
    }

    /// What ⇧⌘H does, in the thread open (None: no thread, and not in a call: nothing).
    pub fn toggle(&self, thread: Option<&str>) -> Option<Toggle> {
        if let Some(m) = &self.mine {
            return Some(Toggle::Leave(m.id.clone()));
        }
        let thread = thread?;
        Some(match self.live(thread) {
            Some(c) => Toggle::Join(c.id.clone()),
            None => Toggle::Pick,
        })
    }

    /// The Thread menu item's title, by what ⇧⌘H would do.
    pub fn toggle_title(&self, thread: Option<&str>) -> &'static str {
        match self.toggle(thread) {
            Some(Toggle::Leave(_)) => "Leave the Call",
            Some(Toggle::Join(_)) => "Join the Call",
            _ => "Start a Call…",
        }
    }

    /// A thread's Call button.
    pub fn button(&self, thread: &str) -> Button {
        if let Some(m) = self.mine.as_ref().filter(|m| thread_of(m) == thread) {
            return Button::Open(m.id.clone());
        }
        match self.live(thread) {
            Some(c) => Button::Join(c.id.clone()),
            None => Button::Start,
        }
    }

    // MARK: core's answers

    /// StartCall's answer: the call is this device's. In a call elsewhere, that one's left once this one has started.
    /// Once its node takes it, it's joined (JoinCall: core opens a call's pane only for someone who joined): now, if
    /// it's live already, else when `take` hears it go live.
    pub fn started(&mut self, call: Call) -> Next {
        let mut next = Next::default();
        if let Some(was) = self.mine.as_ref().filter(|m| m.id != call.id).map(|m| m.id.clone()) {
            self.let_go(&was);
            next.leave = Some(was);
        }
        let live = phase(&call) == Phase::Live;
        let id = call.id.clone();
        self.take(call.clone());
        self.joined(call);
        if live {
            next.join = Some(id);
        }
        next
    }

    /// JoinCall's answer, for a call joined from its card, the bar or ⇧⌘H: it's this device's call, and its panel
    /// comes forward. In another, that one's left now this one has said yes.
    pub fn joined_call(&mut self, call: Call) -> Next {
        let mut next = Next::default();
        if let Some(was) = self.mine.as_ref().filter(|m| m.id != call.id).map(|m| m.id.clone()) {
            self.let_go(&was);
            next.leave = Some(was);
        }
        self.take(call.clone());
        self.joined(call.clone());
        self.ask_open(&call.id);
        next
    }

    /// JoinCall's answer for the call this device started: its panel comes forward, unless it was left meanwhile.
    pub fn joined_started(&mut self, call: Call) {
        if self.mine.as_ref().is_some_and(|m| m.id == call.id) {
            let id = call.id.clone();
            self.take(call);
            self.ask_open(&id);
        } else {
            self.take(call);
        }
    }

    /// JoinCall turned down for the call this device started: it isn't this device's after all.
    pub fn join_failed(&mut self, id: &str) {
        if self.mine.as_ref().is_some_and(|m| m.id == id) {
            self.let_go(id);
        }
    }

    /// A Call as core has it now: an answer, or a `call.started`, `call.updated` or `call.ended` event's. Live, it's its
    /// thread's; ended, it moves to `ended`, and this device's goes. The call this device started is joined once its
    /// node takes it: its id comes back, for JoinCall.
    pub fn take(&mut self, call: Call) -> Option<String> {
        self.changes += 1;
        let thread = thread_of(&call).to_string();
        let live = is_live(&call);
        if live {
            self.ended.remove(&call.id);
            self.live.insert(thread, call.clone());
        } else {
            if self.live.get(&thread).is_some_and(|c| c.id == call.id) {
                self.live.remove(&thread);
            }
            self.ended.insert(call.id.clone(), call.clone());
        }
        let was = self.mine.as_ref().filter(|m| m.id == call.id)?.clone();
        if !live {
            self.let_go(&call.id);
            return None;
        }
        let busy: BTreeSet<String> = busy(&call).iter().map(|w| wait_agent(w).to_string()).collect();
        // in now, or its wait gone: no longer stopping
        self.forced.retain(|a| busy.contains(a));
        // a share of yours core had live and has no longer (the node's "no frames", your pane closing) stops here too;
        // one core hasn't listed yet (an answer that crossed StartCallShare's) stays
        let live: HashSet<String> = call.shares.iter().filter(|s| s.ended_at.as_option().is_none()).map(|s| s.id.clone()).collect();
        self.shares_seen.extend(live.iter().cloned());
        let before = self.my_shares.len();
        let seen = &self.shares_seen;
        self.my_shares.retain(|s| !seen.contains(&s.id) || live.contains(&s.id));
        if self.my_shares.len() != before {
            self.changes += 1;
        }
        let went_live = phase(&was) == Phase::Starting && phase(&call) == Phase::Live;
        let id = call.id.clone();
        self.mine = Some(call);
        went_live.then_some(id)
    }

    /// An ended call's line once, when it was this device's starting one and no machine took it.
    pub fn never_started(c: &Call) -> Option<&'static str> {
        (c.end_reason == pb::call::EndReason::END_REASON_ERROR && c.joined.is_empty()).then_some("The call didn't start: no machine took it.")
    }

    /// ListCalls' answer for a thread (live only): its live call as core has it, or none, when the one this app knew
    /// ended while no event reached here. As `take`, a start of this device's that went live comes back, for JoinCall.
    pub fn took_thread(&mut self, thread: &str, calls: Vec<Call>) -> Option<String> {
        match calls.into_iter().find(is_live) {
            Some(c) => self.take(c),
            None => {
                if let Some(gone) = self.live.remove(thread) {
                    self.ended.insert(gone.id.clone(), gone);
                    self.changes += 1;
                }
                None
            }
        }
    }

    // MARK: acts here

    /// LeaveCall: the call goes from here at once, whatever core answers (leaving never waits on the network). Its id,
    /// for LeaveCall; None when this device is in no call.
    pub fn leave(&mut self) -> Option<String> {
        let id = self.mine.as_ref()?.id.clone();
        self.let_go(&id);
        Some(id)
    }

    /// This device's call pane was let go from the other side (another device took the call, or left it): the call
    /// isn't this device's any more, and nothing's asked of core.
    pub fn dropped(&mut self, id: &str) {
        if self.mine.as_ref().is_some_and(|m| m.id == id) {
            self.let_go(id);
        }
    }

    /// Your mute or hand (None leaves one as it is), here at once: UpdateCallMember's call and the call as it was, to
    /// put back if core says no (`put_back`). None: in no call. Not attached yet, nothing changes here: core's answer
    /// says.
    pub fn update_me(&mut self, muted: Option<bool>, hand: Option<bool>) -> Option<(String, Call)> {
        let call = self.mine.as_mut()?;
        let before = call.clone();
        if let Some(m) = call.members.iter_mut().find(|m| member_id(m) == self.me) {
            if let Some(on) = muted {
                m.muted = on;
            }
            if let Some(up) = hand {
                m.hand = up;
            }
            let now = call.clone();
            self.put(now);
        }
        Some((before.id.clone(), before))
    }

    /// UpdateCallMember turned down: the call as it was, unless it's not this device's any more.
    pub fn put_back(&mut self, before: Call) {
        if self.mine.as_ref().is_some_and(|m| m.id == before.id) {
            self.put(before);
        }
    }

    /// InviteCall's answer: with `force`, those agents' runs are stopping from here until they join.
    pub fn invited(&mut self, call: Call, agents: &[String], force: bool) {
        if force && self.mine.as_ref().is_some_and(|m| m.id == call.id) {
            self.forced.extend(agents.iter().cloned());
        }
        self.take(call);
    }

    fn joined(&mut self, call: Call) {
        self.joined_here.insert(call.id.clone());
        self.mine = Some(call);
        self.changes += 1;
    }

    fn ask_open(&mut self, id: &str) {
        if self.mine.as_ref().is_some_and(|m| m.id == id && phase(m) == Phase::Live) {
            self.open = Some(id.to_string());
        }
    }

    fn let_go(&mut self, id: &str) {
        self.mine = None;
        self.forced.clear();
        // leaving, ended, switched: nothing goes on showing
        self.my_shares.clear();
        self.shares_seen.clear();
        self.joined_here.remove(id);
        if self.open.as_deref() == Some(id) {
            self.open = None;
        }
        self.changes += 1;
    }

    /// this device's call changed here: in `mine` and its thread's
    fn put(&mut self, call: Call) {
        if is_live(&call) {
            self.live.insert(thread_of(&call).to_string(), call.clone());
        }
        self.mine = Some(call);
        self.changes += 1;
    }
}

/// What Show in Call shows (ShowCall's blocks; Calls.swift's `CallShow`): a post's words and files, a task's card as its
/// ref and title (core links the ref), a file.
pub mod show {
    use crate::{from, pb};
    use serde_json::json;

    /// a post's own blocks, as it has them: its words and its files, at most the 8 ShowCall takes
    pub fn post(p: &pb::Post) -> Vec<pb::Block> {
        p.blocks.iter().take(8).cloned().collect()
    }

    pub fn task(r#ref: &str, title: &str) -> Vec<pb::Block> {
        vec![from(json!({"text": {"markdown": format!("**{ref}** {title}", ref = r#ref)}}))]
    }

    /// a file (`file_N`), as a post's files block holds one
    pub fn file(id: &str) -> Vec<pb::Block> {
        vec![from(json!({"files": {"files": [{"file": {"id": id}}]}}))]
    }
}


/// The pictures on this Mac of those a call names (in it, asked in, ever in, who started it) and of `me` (a handle), by
/// handle, for their faces: only theirs are asked for, not the whole board's.
pub fn pictures(board: &(impl crate::Board + ?Sized), c: &Call, members: &[pb::Member], me: &str) -> HashMap<String, std::path::PathBuf> {
    let refs = c.members.iter().filter_map(|m| m.member.as_option()).chain(&c.agents).chain(&c.joined).chain(c.started_by.as_option());
    let ids: HashSet<&str> = refs.map(|r| r.id.as_str()).collect();
    let named = members.iter().filter(|m| ids.contains(m.id.as_str()) || (!me.is_empty() && m.handle == me));
    named.filter_map(|m| Some((m.handle.clone(), crate::files::member_picture(board, m.avatar_url.as_deref())?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::from;
    use serde_json::{Value, json};

    fn call(v: Value) -> Call {
        from(v)
    }

    fn live(id: &str, thread: &str, members: &[(&str, bool)]) -> Call {
        call(json!({"id": id, "channel": {"id": thread}, "machine": {"id": "machine_1", "name": "mac-m4"}, "state": "STATE_LIVE",
                    "startedAt": "2026-11-12T10:00:00Z",
                    "members": members.iter().map(|(m, agent)| json!({"member": {"id": m}, "agent": agent})).collect::<Vec<_>>()}))
    }

    fn ended(c: Call, reason: &str) -> Call {
        let mut v = serde_json::to_value(&c).unwrap();
        v["state"] = json!("STATE_ENDED");
        v["endReason"] = json!(reason);
        v["endedAt"] = json!("2026-11-12T10:14:10Z");
        v["members"] = json!([]);
        from(v)
    }

    /// A call's faces ask for the pictures of those it names and yours, never the rest of the board's.
    #[test]
    fn a_call_asks_only_for_its_peoples_pictures() {
        let mut board = crate::FixtureBoard::new();
        let log = board.log_media();
        let people: Vec<pb::Member> = ["ana", "bo", "di"]
            .iter()
            .enumerate()
            .map(|(i, h)| from(json!({"id": format!("mem_{i}"), "handle": h, "avatarUrl": format!("/media/{h}/avatar.webp")})))
            .collect();
        let got = pictures(&board, &live("call_1", "ch_1", &[("mem_0", false)]), &people, "di");
        assert!(got.is_empty(), "none on this Mac yet");
        assert_eq!(log.lock().unwrap().iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["ana", "di"]);
    }

    /// 2026-11-12T10:06:12Z: 6:12 after the calls here started
    const NOW: i64 = 1_794_477_972;

    #[test]
    fn a_call_reads_as_core_has_it_and_says_how_long_in_swifts_words() {
        let c = live("call_1", "ch_30001", &[("mem_2", false), ("mem_20805", true)]);
        assert_eq!((phase(&c), thread_of(&c), machine_of(&c)), (Phase::Live, "ch_30001", "mac-m4"));
        assert_eq!(people_in(&c).len(), 1);
        assert_eq!(agents_in(&c).len(), 1);
        assert!(member(&c, "mem_2").is_some() && member(&c, "").is_none());
        assert_eq!(length(&c, NOW), Some(372));
        assert_eq!((clock(372), clock(42), clock(3760)), ("6:12".into(), "0:42".into(), "1:02:40".into()));
        assert_eq!((spoken(40), spoken(14 * 60 + 10), spoken(3600), spoken(3720)), ("40 s".into(), "14 min".into(), "1 h".into(), "1 h 2 min".into()));
        // no state said: ended once it has an end
        let mut v = serde_json::to_value(&c).unwrap();
        v.as_object_mut().unwrap().remove("state");
        assert_eq!(phase(&from(v.clone())), Phase::Live);
        v["endReason"] = json!("END_REASON_EMPTY");
        assert_eq!(phase(&from(v)), Phase::Ended);
        assert_eq!(names(&["A".into(), "B".into(), "C".into()]), "A, B and C");
        assert_eq!(names(&["A".into(), "B".into()]), "A and B");
    }

    #[test]
    fn an_ended_card_says_why_with_its_machine_by_name() {
        let name = |m: &pb::MemberRef| m.name.clone();
        let agent = |m: &pb::MemberRef| m.id == "mem_20805";
        let base = live("call_1", "ch_1", &[]);
        let mut by = serde_json::to_value(ended(base.clone(), "END_REASON_ENDED")).unwrap();
        by["endedBy"] = json!({"id": "mem_3", "name": "James Briggs"});
        assert_eq!(ended_words(&from(by.clone()), "mem_2", &name, &agent), "ended by James Briggs");
        assert_eq!(ended_words(&from(by), "mem_3", &name, &agent), "ended by you");
        let mut empty = serde_json::to_value(ended(base.clone(), "END_REASON_EMPTY")).unwrap();
        empty["joined"] = json!([{"id": "mem_20805"}]);
        assert_eq!(ended_words(&from(empty.clone()), "mem_2", &name, &agent), "nobody joined", "an agent's call nobody came to");
        empty["joined"] = json!([{"id": "mem_20805"}, {"id": "mem_2"}]);
        assert_eq!(ended_words(&from(empty), "mem_2", &name, &agent), "everyone left");
        assert_eq!(ended_words(&ended(base.clone(), "END_REASON_ERROR"), "", &name, &agent), "couldn't start on mac-m4");
        let mut kept = serde_json::to_value(ended(base.clone(), "END_REASON_ERROR")).unwrap();
        kept["joined"] = json!([{"id": "mem_2"}]);
        assert_eq!(ended_words(&from(kept), "", &name, &agent), "stopped: mac-m4 couldn't keep it");
        assert_eq!(ended_words(&ended(base, "END_REASON_SHUTDOWN"), "", &name, &agent), "mac-m4 went offline");
    }

    #[test]
    fn a_busy_agent_is_one_not_in_yet_and_says_what_its_run_is_doing() {
        let mut v = serde_json::to_value(live("call_1", "ch_1", &[("mem_22", true)])).unwrap();
        v["waiting"] = json!([{"agent": {"id": "mem_21026"}, "run": {"id": "run_9"}, "channel": {"id": "ch_9"}}, {"agent": {"id": "mem_22"}, "run": {"id": "run_8"}}]);
        let c: Call = from(v);
        let b = busy(&c);
        assert_eq!(b.iter().map(|w| wait_agent(w)).collect::<Vec<_>>(), ["mem_21026"], "a face the node has wins");
        assert_eq!(busy_words(b[0], false, Some("#pm-voice")), "Busy: finishing a run in #pm-voice");
        assert_eq!(busy_words(b[0], false, None), "Busy: finishing a run");
        assert_eq!(busy_words(b[0], true, Some("#pm-voice")), "Stopping its run to join");
        let joining: pb::CallWait = from(json!({"agent": {"id": "mem_21026"}}));
        assert_eq!(busy_words(&joining, true, None), "Joining", "its run just ended");
        assert!(busy(&ended(c, "END_REASON_ENDED")).is_empty(), "none once it has ended");
    }

    #[test]
    fn starting_a_call_joins_it_once_its_node_takes_it_and_brings_its_panel_forward() {
        let mut s = CallStore::new("mem_2");
        let mut starting = serde_json::to_value(live("call_5", "ch_30001", &[])).unwrap();
        starting["state"] = json!("STATE_STARTING");
        let next = s.started(from(starting));
        assert_eq!(next, Next::default(), "starting: no join yet");
        assert_eq!(s.button("ch_30001"), Button::Open("call_5".into()));
        assert_eq!(s.button("ch_30001").title(&s, NOW), "Starting…");
        assert!(!s.may_open("call_5"), "not live yet");
        // the node took it: the event says live, and the join is the board's to send
        let went = s.take(live("call_5", "ch_30001", &[]));
        assert_eq!(went.as_deref(), Some("call_5"));
        assert!(s.take_open().is_none(), "forward only once joined");
        s.joined_started(live("call_5", "ch_30001", &[("mem_2", false)]));
        assert_eq!(s.take_open().as_deref(), Some("call_5"));
        assert!(s.take_open().is_none(), "once");
        assert!(s.may_open("call_5"));
        assert!(s.my_member().is_some(), "attached");
        assert_eq!(s.button("ch_30001").title(&s, NOW), "In the Call · 6:12");
        assert_eq!(s.toggle_title(Some("ch_30001")), "Leave the Call");
    }

    #[test]
    fn a_start_already_live_there_answers_with_that_call_and_a_new_one_leaves_the_last() {
        let mut s = CallStore::new("mem_2");
        s.joined_call(live("call_1", "ch_1", &[("mem_2", false)]));
        assert_eq!(s.start_plan("ch_1"), Start::Open("call_1".into()));
        s.take(live("call_2", "ch_2", &[("mem_3", false)]));
        assert_eq!(s.start_plan("ch_2"), Start::Join("call_2".into()));
        assert_eq!(s.start_plan("ch_3"), Start::Start);
        let next = s.joined_call(live("call_2", "ch_2", &[("mem_3", false), ("mem_2", false)]));
        assert_eq!(next.leave.as_deref(), Some("call_1"), "the call elsewhere is left");
        assert_eq!(s.mine().map(|m| m.id.as_str()), Some("call_2"));
        assert!(!s.may_open("call_1"));
        let next = s.started(live("call_3", "ch_3", &[]));
        assert_eq!((next.leave.as_deref(), next.join.as_deref()), (Some("call_2"), Some("call_3")), "live at once: joined now");
    }

    #[test]
    fn the_toggle_leaves_joins_or_picks_by_what_this_device_knows() {
        let mut s = CallStore::new("mem_2");
        assert_eq!(s.toggle(None), None, "no thread, no call: nothing");
        assert_eq!(s.toggle(Some("ch_1")), Some(Toggle::Pick));
        assert_eq!(s.toggle_title(Some("ch_1")), "Start a Call…");
        s.take(live("call_1", "ch_1", &[("mem_3", false)]));
        assert_eq!(s.toggle(Some("ch_1")), Some(Toggle::Join("call_1".into())));
        assert_eq!(s.toggle_title(Some("ch_1")), "Join the Call");
        assert_eq!(s.button("ch_1"), Button::Join("call_1".into()));
        assert_eq!(s.button("ch_1").help(), "Join this channel's call (⇧⌘H)");
        s.joined_call(live("call_1", "ch_1", &[("mem_3", false), ("mem_2", false)]));
        assert_eq!(s.toggle(Some("ch_9")), Some(Toggle::Leave("call_1".into())), "leave from anywhere");
        assert_eq!(s.leave().as_deref(), Some("call_1"));
        assert!(s.mine().is_none() && !s.may_open("call_1"), "gone here at once");
        assert_eq!(s.leave(), None);
        assert_eq!(s.toggle(Some("ch_1")), Some(Toggle::Join("call_1".into())), "still live: others are in");
    }

    #[test]
    fn mute_and_hand_show_at_once_and_go_back_if_core_says_no() {
        let mut s = CallStore::new("mem_2");
        assert!(s.update_me(Some(true), None).is_none(), "in no call");
        s.joined_call(live("call_1", "ch_1", &[("mem_2", false)]));
        let (id, before) = s.update_me(Some(true), Some(true)).unwrap();
        assert_eq!(id, "call_1");
        let me = s.my_member().unwrap();
        assert!(me.muted && me.hand);
        assert!(s.live("ch_1").map(|c| c.members[0].muted).unwrap(), "the thread's too");
        s.put_back(before);
        assert!(!s.my_member().unwrap().muted, "back as it was");
        // not attached yet: nothing here, core's answer says
        let mut t = CallStore::new("mem_2");
        t.joined_call(live("call_1", "ch_1", &[]));
        assert!(t.update_me(Some(true), None).is_some());
        assert!(t.my_member().is_none());
    }

    #[test]
    fn an_end_moves_the_call_to_ended_and_lets_this_devices_go() {
        let mut s = CallStore::new("mem_2");
        s.joined_call(live("call_1", "ch_1", &[("mem_2", false)]));
        let v = s.version();
        assert_eq!(s.take(ended(live("call_1", "ch_1", &[]), "END_REASON_ENDED")), None);
        assert!(s.version() > v);
        assert!(s.mine().is_none() && s.live("ch_1").is_none());
        assert_eq!(s.call("call_1").map(phase), Some(Phase::Ended), "its card still knows it");
        assert!(!s.ask("call_1"), "known: nothing to ask");
        assert!(s.ask("call_9") && !s.ask("call_9"), "once a run");
        s.unask("call_9");
        assert!(s.ask("call_9"), "asked again after a failure");
        // a thread whose call ended while no event came
        s.take(live("call_2", "ch_2", &[("mem_3", false)]));
        assert_eq!(s.took_thread("ch_2", vec![]), None);
        assert!(s.live("ch_2").is_none());
        assert_eq!(s.call("call_2").map(|c| c.id.as_str()), Some("call_2"));
        let mut nobody = serde_json::to_value(ended(live("call_3", "ch_3", &[]), "END_REASON_ERROR")).unwrap();
        nobody["joined"] = json!([]);
        assert_eq!(CallStore::never_started(&from(nobody)), Some("The call didn't start: no machine took it."));
    }

    fn share(id: &str, no: u32, kind: &str, title: &str) -> pb::CallShare {
        from(json!({"id": id, "no": no, "member": {"id": "mem_2"}, "kind": kind, "title": title, "startedAt": "2026-11-12T10:01:00Z"}))
    }

    #[test]
    fn your_shares_are_kept_until_core_stops_listing_them_and_go_when_you_leave() {
        let mut s = CallStore::new("mem_2");
        s.joined_call(live("call_1", "ch_1", &[("mem_2", false)]));
        assert!(!s.shared(share("share_1", 1, "KIND_SCREEN", "Display 1"), "call_9"), "not this device's call");
        assert!(s.shared(share("share_1", 1, "KIND_SCREEN", "Display 1"), "call_1"));
        assert!(s.shared(share("share_2", 2, "KIND_CAMERA", "FaceTime HD Camera"), "call_1"));
        assert_eq!(sharing_words(s.my_shares()), "Sharing Display 1 and FaceTime HD Camera");
        assert_eq!(s.same_kind(pb::call_share::Kind::KIND_SCREEN).map(|s| s.id.as_str()), Some("share_1"));
        assert!(s.same_kind(pb::call_share::Kind::KIND_PANE).is_none(), "panes: up to 4");
        // core lists both live, then share_1 no more (its node had no frames): it stops here
        let mut v = serde_json::to_value(live("call_1", "ch_1", &[("mem_2", false)])).unwrap();
        v["shares"] = json!([serde_json::to_value(share("share_1", 1, "KIND_SCREEN", "Display 1")).unwrap(), serde_json::to_value(share("share_2", 2, "KIND_CAMERA", "c")).unwrap()]);
        s.take(from(v.clone()));
        v["shares"] = json!([serde_json::to_value(share("share_2", 2, "KIND_CAMERA", "c")).unwrap()]);
        s.take(from(v.clone()));
        assert_eq!(s.my_shares().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["share_2"]);
        // one core hasn't listed yet stays
        s.shared(share("share_3", 3, "KIND_PANE", "Kitchen camera"), "call_1");
        s.take(from(v));
        assert!(s.sharing("share_3"));
        assert_eq!(s.unshare("share_3").map(|s| s.no), Some(3));
        assert!(s.unshare("share_3").is_none());
        assert_eq!(s.unshare_all().len(), 1);
        s.shared(share("share_4", 4, "KIND_SCREEN", "Display 2"), "call_1");
        s.leave();
        assert!(s.my_shares().is_empty(), "leaving stops them all");
        assert_eq!(share_title("  ", pb::call_share::Kind::KIND_CAMERA), "Camera");
        assert_eq!(share_title(&"x".repeat(90), pb::call_share::Kind::KIND_SCREEN).len(), 80);
        assert_eq!(sharing_words(&[]), "");
    }

    #[test]
    fn force_invite_says_stopping_until_the_agent_joins() {
        let mut s = CallStore::new("mem_2");
        let mut v = serde_json::to_value(live("call_1", "ch_1", &[("mem_2", false)])).unwrap();
        v["waiting"] = json!([{"agent": {"id": "mem_21026"}, "run": {"id": "run_9"}}]);
        s.joined_call(from(v.clone()));
        s.invited(from(v.clone()), &["mem_21026".into()], true);
        assert!(s.forced().contains("mem_21026"));
        // in now: no longer stopping
        v["members"] = json!([{"member": {"id": "mem_2"}}, {"member": {"id": "mem_21026"}, "agent": true}]);
        s.take(from(v));
        assert!(s.forced().is_empty());
        s.reset("mem_3");
        assert!(s.mine().is_none() && s.me() == "mem_3");
    }
}
