//! Approvals and letting a device in (VEL-105 step 1), as the Swift app has them (ios/MessageBoard/Support/
//! Approvals.swift and TrustedDevices.swift, shared with the Mac).
//!
//! An approval is a card asking to act as you: a command on one of your machines (`pm`'s writes), a node reading as you
//! while `pm`'s view is open, or core's own setup and upgrade cards (ApprovalService). Approve is signed by this Mac's
//! device after the owner's check (Touch ID or the password), over the card's hash, which this Mac works out again from
//! the card as served before it signs, so what's signed is what's shown. Deny is unsigned: it grants nothing.
//!
//! A device waiting to be let in (core's push "Let James's iPad in?") is let in by a device that's in, signing
//! `device.join` (JoinDevice), after the owner's check; Not mine forgets it unsigned (DeleteDevice), as it was never in.
//!
//! Next works out the hash of command and read cards. A setup or upgrade card's hash covers core's own rows, which the
//! typed API serves by reference (its agent by id, its profile as an extension), so Next shows those with Approve off
//! and says to approve them in the Pointman app, for now.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::pb;

// ---------------------------------------------------------------- the card

/// What kind of card (Approval.Kind).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// a node's command acting as you
    Command,
    /// core's card for a spawn whose profile's dependencies aren't in place
    Setup,
    /// core's card for a profile release that asks for more
    Upgrade,
    /// a node reading as you (GET routes only) while `pm`'s view is open
    Read,
    /// a newer core's: shown, never signed
    Other(i32),
}

/// Where it's got to (Approval.State).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Approved,
    Denied,
    Expired,
    Done,
    Other,
}

impl State {
    /// as Swift words it ("It's denied already.")
    pub fn word(self) -> &'static str {
        match self {
            State::Pending => "pending",
            State::Approved => "approved",
            State::Denied => "denied",
            State::Expired => "expired",
            State::Done => "done",
            State::Other => "decided",
        }
    }

    /// How far it has got: an answer or event older than what's shown never moves a card back (Approval.rank).
    pub fn rank(self) -> u8 {
        match self {
            State::Pending => 0,
            State::Approved => 1,
            _ => 2,
        }
    }
}

/// A call it made as you.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub method: String,
    pub path: String,
    /// its answer's status; None while it runs
    pub status: Option<i32>,
    /// when, unix seconds
    pub at: f64,
}

/// A read card's process that asked, as its node saw it (PT-10). Signed as served.
#[derive(Clone, Debug, PartialEq)]
pub struct Asker {
    /// its command line (pm)
    pub command: String,
    /// its controlling terminal (ttys004)
    pub tty: String,
    pub pid: i32,
    /// when it asked, as the node wrote it
    pub at: String,
}

/// A setup card's line: the profile, the agent it spawns and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub profile: String,
    pub version: String,
    /// the agent's handle (or id, should core give only that)
    pub agent: String,
    pub machine: String,
}

/// An upgrade card's line: the profile and its versions.
#[derive(Clone, Debug, PartialEq)]
pub struct Upgrade {
    pub profile: String,
    pub from: String,
    pub to: String,
}

/// One card, as core serves it.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    /// apr_12
    pub id: String,
    pub kind: Kind,
    /// the machines it acts from, as text: their names joined with ", " (what its hash and a signature cover)
    pub machine: String,
    /// the node's token's name; a setup card's spawner; an upgrade card's profile repo
    pub asked_by: String,
    /// the command as typed
    pub command: String,
    /// one line: what it does
    pub summary: String,
    /// the routes its calls may take: (method, path)
    pub routes: Vec<(String, String)>,
    /// how many calls at most (a read card's: 0, as its calls aren't counted)
    pub limit: i64,
    /// what a device signs: the card's hash, as core works it out
    pub request_sha256: String,
    pub state: State,
    /// unix seconds
    pub created: f64,
    /// its expiry as core writes it (`2026-11-13T19:40:00.123Z`): what its hash covers
    pub expires_at: String,
    /// its expiry, unix seconds
    pub expires: Option<f64>,
    pub approved_at: Option<f64>,
    /// approved: its calls run until then, or until the command's done
    pub ends: Option<f64>,
    /// the fingerprint of the device that approved or denied it
    pub decided_by_device: Option<String>,
    pub calls: Vec<Call>,
    /// a read card's: the seconds it reads for once approved
    pub lasts: Option<i64>,
    pub asker: Option<Asker>,
    pub setup: Option<Setup>,
    pub upgrade: Option<Upgrade>,
    /// a setup or upgrade card's: how many calls Approve runs
    pub plan: usize,
}

/// A timestamp's (seconds, nanos) as unix seconds.
fn at((s, n): (i64, i32)) -> f64 {
    s as f64 + f64::from(n) / 1e9
}

/// A timestamp's (seconds, nanos) as core writes one (`iso`: milliseconds, then Z). Core's typed API reads its own
/// text back into the timestamp, so this is that text again.
pub fn written((s, n): (i64, i32)) -> String {
    format!("{}.{:03}Z", crate::iso(s).trim_end_matches('Z'), n.max(0) / 1_000_000)
}

impl Approval {
    /// The card as core's typed API serves it.
    pub fn of(a: &pb::Approval) -> Approval {
        use pb::approval::{Kind as K, State as S};
        let kind = if a.kind == K::KIND_COMMAND {
            Kind::Command
        } else if a.kind == K::KIND_SETUP {
            Kind::Setup
        } else if a.kind == K::KIND_UPGRADE {
            Kind::Upgrade
        } else if a.kind == K::KIND_READ {
            Kind::Read
        } else {
            Kind::Other(a.kind.to_i32())
        };
        let state = if a.state == S::STATE_PENDING {
            State::Pending
        } else if a.state == S::STATE_APPROVED {
            State::Approved
        } else if a.state == S::STATE_DENIED {
            State::Denied
        } else if a.state == S::STATE_EXPIRED {
            State::Expired
        } else if a.state == S::STATE_DONE {
            State::Done
        } else {
            State::Other
        };
        let expiry = a.expires_at.as_option().map(|t| (t.seconds, t.nanos));
        let machines: Vec<&str> = a.machines.iter().map(|m| if m.name.is_empty() { m.id.as_str() } else { m.name.as_str() }).collect();
        Approval {
            id: a.id.clone(),
            kind,
            machine: machines.join(", "),
            asked_by: a.asked_by.clone(),
            command: a.command.clone(),
            summary: a.summary.clone(),
            routes: a.routes.iter().map(|r| (r.method.clone(), r.path.clone())).collect(),
            limit: i64::from(a.limit),
            request_sha256: a.request_sha256.clone(),
            state,
            created: a.created_at.as_option().map(|t| at((t.seconds, t.nanos))).unwrap_or(0.),
            expires_at: expiry.map(written).unwrap_or_default(),
            expires: expiry.map(at),
            approved_at: a.approved_at.as_option().map(|t| at((t.seconds, t.nanos))),
            ends: a.ends_at.as_option().map(|t| at((t.seconds, t.nanos))),
            decided_by_device: a.decided_by_device.clone(),
            calls: a
                .calls
                .iter()
                .map(|c| Call {
                    method: c.method.clone(),
                    path: c.path.clone(),
                    status: c.status,
                    at: c.at.as_option().map(|t| at((t.seconds, t.nanos))).unwrap_or(0.),
                })
                .collect(),
            lasts: a.lasts.as_option().map(|d| d.seconds),
            asker: a.asker.as_option().map(|k| Asker { command: k.command.clone(), tty: k.tty.clone(), pid: k.pid, at: k.at.clone() }),
            setup: a.setup.as_option().map(|s| Setup {
                profile: s.profile.as_option().map(|p| p.id.clone()).unwrap_or_default(),
                version: s.version.clone(),
                agent: s.agent.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).unwrap_or_default(),
                machine: s.machine.as_option().map(|m| if m.name.is_empty() { m.id.clone() } else { m.name.clone() }).unwrap_or_default(),
            }),
            upgrade: a.upgrade.as_option().map(|u| Upgrade {
                profile: u.profile.as_option().map(|p| p.id.clone()).unwrap_or_default(),
                from: u.from_version.clone(),
                to: u.to_version.clone(),
            }),
            plan: a.plan.len(),
        }
    }

    pub fn is_read(&self) -> bool {
        self.kind == Kind::Read
    }

    pub fn is_pending(&self) -> bool {
        self.state == State::Pending
    }

    /// Still waiting on you at `now`: pending, inside its time. Only then can it be approved or denied.
    pub fn is_open(&self, now: f64) -> bool {
        self.is_pending() && self.expires.is_some_and(|e| now < e)
    }

    /// Whole seconds left to decide it at `now` (0 once it's past).
    pub fn seconds_left(&self, now: f64) -> i64 {
        self.expires.map_or(0, |e| (e - now).ceil().max(0.) as i64)
    }

    /// Approved, its calls running or run: not a card another owner's choice closed (Swift's approvedNow).
    pub fn approved_now(&self) -> bool {
        self.state == State::Approved || (self.state == State::Done && self.approved_at.is_some())
    }

    /// What its hash covers (core's approvals.card_sha256): its command, routes, limit, machine and expiry; a read
    /// card's kind, lasts and asker. None for a card whose hash this app can't rebuild whole: a setup or upgrade card's
    /// (see the top of this file), a newer core's kind, a read card with no `lasts`.
    pub fn card(&self) -> Option<Canon> {
        let mut f: BTreeMap<String, Canon> = BTreeMap::new();
        f.insert("command".into(), Canon::Str(self.command.clone()));
        let routes = self
            .routes
            .iter()
            .map(|(m, p)| Canon::obj([("method", Canon::Str(m.clone())), ("path", Canon::Str(p.clone()))]))
            .collect();
        f.insert("routes".into(), Canon::List(routes));
        f.insert("limit".into(), Canon::Int(self.limit));
        f.insert("machine".into(), Canon::Str(self.machine.clone()));
        f.insert("expires_at".into(), Canon::Str(self.expires_at.clone()));
        match self.kind {
            Kind::Command => {}
            Kind::Read => {
                f.insert("kind".into(), Canon::Str("read".into()));
                f.insert("lasts".into(), Canon::Int(self.lasts?));
                if let Some(a) = &self.asker {
                    f.insert(
                        "asker".into(),
                        Canon::obj([
                            ("command", Canon::Str(a.command.clone())),
                            ("tty", Canon::Str(a.tty.clone())),
                            ("pid", Canon::Int(i64::from(a.pid))),
                            ("at", Canon::Str(a.at.clone())),
                        ]),
                    );
                }
            }
            Kind::Setup | Kind::Upgrade | Kind::Other(_) => return None,
        }
        Some(Canon::Obj(f))
    }

    /// SHA-256 of the card's canonical JSON, lowercase hex: what core's `request_sha256` should be.
    pub fn card_sha256(&self) -> Option<String> {
        self.card().map(|c| hex(&Sha256::digest(c.text().as_bytes())))
    }

    /// The card shown is the card core asks this device to sign (Swift's matchesCard). When it isn't, Approve can't
    /// be pressed.
    pub fn matches_card(&self) -> bool {
        self.card_sha256().is_some_and(|h| h == self.request_sha256)
    }

    /// Why it can't be approved at `now`, if it can't (ApprovalSigning.refusal): decided or out of time, a kind this
    /// app doesn't sign, or a card that isn't the one signed.
    pub fn refusal(&self, now: f64) -> Option<String> {
        if !self.is_pending() {
            return Some(format!("It's {} already.", self.state.word()));
        }
        if !self.is_open(now) {
            return Some(EXPIRED.into());
        }
        match self.kind {
            Kind::Setup | Kind::Upgrade => return Some(IN_THE_APP.into()),
            Kind::Other(_) => return Some(UPDATE_APP.into()),
            Kind::Read if self.lasts.is_none() => return Some(UPDATE_APP.into()),
            _ => {}
        }
        if !self.matches_card() {
            return Some(NOT_THIS_CARD.into());
        }
        None
    }

    /// What Approve signs, beside the workspace, machine, time and nonce (ApprovalSigning.payload):
    /// `{op: "approval", id, request_sha256}`.
    pub fn approve_fields(&self) -> Vec<(&'static str, Value)> {
        vec![("op", json!("approval")), ("id", json!(self.id)), ("request_sha256", json!(self.request_sha256))]
    }

    /// What the owner's check says it's for: "let mac-m4 run pm post as you", "let mac-m4 read as you for 12 h".
    pub fn check_reason(&self) -> String {
        if self.is_read() {
            format!("let {} read as you for {}", self.machine, span(self.lasts.unwrap_or(0)))
        } else {
            format!("let {} run {} as you", self.machine, self.command)
        }
    }

    /// "2 routes, up to 12 calls"; a read card's (no limit): the routes alone
    pub fn routes_line(&self) -> String {
        let n = self.routes.len();
        let mut out = format!("{n} route{}", if n == 1 { "" } else { "s" });
        if self.limit > 0 {
            out += &format!(", up to {} call{}", self.limit, if self.limit == 1 { "" } else { "s" });
        }
        out
    }

    /// The decided card's line (ApprovalCard.outcome), its times through `time` (the window's clock: "20:40").
    pub fn outcome(&self, time: &dyn Fn(f64) -> String) -> String {
        let done = self.calls.iter().filter(|c| c.status.is_some()).count();
        let running = self.calls.len() - done;
        let mut ran = format!("{done} call{} ran", if done == 1 { "" } else { "s" });
        if running > 0 {
            ran += &format!(", {running} running");
        }
        if self.is_read() {
            return match self.state {
                State::Approved => format!("Approved: read-only{}", self.ends.map(|e| format!(" until {}", time(e))).unwrap_or_default()),
                State::Done => "Done: no longer reading as you".into(),
                State::Denied => format!("Denied: nothing read on {}", self.machine),
                State::Expired | State::Pending => "Expired: nothing read".into(),
                State::Other => "Decided".into(),
            };
        }
        match self.state {
            State::Approved => match (&self.upgrade, &self.setup) {
                (Some(u), _) => format!("Approved: {} {} · {ran}", u.profile, u.to),
                (None, Some(s)) => format!("Approved: setting up @{} · {ran}", s.agent),
                (None, None) => format!("Approved: running as you{} · {ran}", self.ends.map(|e| format!(" until {}", time(e))).unwrap_or_default()),
            },
            State::Done => format!("Done · {ran}"),
            // what happened and to whom (loupe, thread 28818): Swift's "Denied: nothing ran", with the machine
            State::Denied => format!("Denied: nothing ran on {}", self.machine),
            // out of time here before core's event
            State::Expired | State::Pending => "Expired: nothing ran".into(),
            State::Other => "Decided".into(),
        }
    }
}

/// Approve on a card that has run out of time.
pub const EXPIRED: &str = "It expired before it was approved: nothing ran. Run the command again.";
/// A kind this app doesn't know: shown, never signed (ApprovalSigning.updateApp).
pub const UPDATE_APP: &str = "This version of Pointman can't approve this kind of request. Update the app to approve it.";
/// A setup or upgrade card, for now (the top of this file).
pub const IN_THE_APP: &str = "Pointman Next can't approve setup or upgrade cards yet: approve this one in the Pointman app.";
/// A card whose hash isn't the card's.
pub const NOT_THIS_CARD: &str = "This card isn't the one core asks this device to sign, so it can't be approved.";
/// Approve with no device key that's in, as VEL-83's cards say it.
pub const NO_KEY: &str = crate::posts::NO_KEY;
/// The start of the line when core turns an Approve down.
pub const APPROVE_REFUSED: &str = "Couldn't approve it";
/// The start of the line when core turns a Deny down.
pub const DENY_REFUSED: &str = "Couldn't deny it";

/// "9:41"; a setup card's day, "23:59:41" (ApprovalCard.clock)
pub fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

/// How long a read card lasts: "12 h", "10 min", "1 h 30 min", "45 s" (ApprovalCard.span)
pub fn span(seconds: i64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut parts = vec![];
    if h > 0 {
        parts.push(format!("{h} h"));
    }
    if m > 0 {
        parts.push(format!("{m} min"));
    }
    if s > 0 || seconds <= 0 {
        parts.push(format!("{} s", s.max(0)));
    }
    parts.join(" ")
}

/// A read card's line before it's approved: "Read-only, for 12 h once approved"
pub fn read_only(lasts: i64) -> String {
    format!("Read-only, for {} once approved", span(lasts))
}

/// A read card's asker: "Asked by pm on ttys004 (pid 4242) at 10:02 UTC" (its time as the node sent it when it isn't
/// ISO 8601).
pub fn asker_line(a: &Asker) -> String {
    let at = utc_hm(&a.at).map(|hm| format!("{hm} UTC")).unwrap_or_else(|| a.at.clone());
    format!("Asked by {} on {} (pid {}) at {at}", a.command, a.tty, a.pid)
}

/// "10:02" of an ISO 8601 UTC time ("2026-10-21T10:02:11Z"); None for other text.
fn utc_hm(t: &str) -> Option<String> {
    let b = t.as_bytes();
    let ok = b.len() >= 17 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && b[13] == b':' && t.ends_with('Z');
    ok.then(|| t[11..16].to_string())
}

// ---------------------------------------------------------------- the list, as this device keeps it

/// Core's cards, kept as Swift's AppModel keeps them (keepApprovals, keepApproval): those waiting on you, and those
/// this device decided until they're dismissed, newest first.
#[derive(Clone, Debug, Default)]
pub struct Kept {
    pub list: Vec<Approval>,
    /// the ones this device approved or denied (shown decided until dismissed)
    pub decided_here: Vec<String>,
    /// one at a time, wherever it's pressed
    pub deciding: Vec<String>,
}

impl Kept {
    /// Core's list: those it no longer has pending go unless this device decided them; the rest are kept as the
    /// newest of what's here and what came.
    pub fn keep_all(&mut self, pending: Vec<Approval>) {
        let ids: Vec<&str> = pending.iter().map(|a| a.id.as_str()).collect();
        self.list.retain(|a| ids.contains(&a.id.as_str()) || self.decided_here.contains(&a.id));
        for a in pending {
            self.merge(a);
        }
        self.sort();
    }

    /// One as it is now (an event, or an Approve's or Deny's answer). One decided on another of your devices goes.
    pub fn keep(&mut self, a: Approval) {
        if !a.is_pending() && !self.decided_here.contains(&a.id) {
            self.list.retain(|x| x.id != a.id);
        } else {
            self.merge(a);
        }
        self.sort();
    }

    fn merge(&mut self, a: Approval) {
        match self.list.iter().position(|x| x.id == a.id) {
            Some(i) => {
                let x = &self.list[i];
                if a.state.rank() > x.state.rank() || (a.state.rank() == x.state.rank() && a.calls.len() >= x.calls.len()) {
                    self.list[i] = a;
                }
            }
            None => self.list.push(a),
        }
    }

    fn sort(&mut self) {
        self.list.sort_by(|a, b| b.created.partial_cmp(&a.created).unwrap_or(std::cmp::Ordering::Equal));
    }

    /// What Needs you shows at `now` (shownApprovals): those waiting on you, and those this device decided.
    pub fn shown(&self, now: f64) -> Vec<Approval> {
        self.list.iter().filter(|a| a.is_open(now) || self.decided_here.contains(&a.id)).cloned().collect()
    }

    /// For the badge (approvalsWaiting).
    pub fn waiting(&self, now: f64) -> usize {
        self.list.iter().filter(|a| a.is_open(now)).count()
    }

    /// Off the list here (a decided one, read).
    pub fn dismiss(&mut self, id: &str) {
        self.decided_here.retain(|x| x != id);
        self.list.retain(|a| a.id != id || a.is_pending());
    }

    pub fn get(&self, id: &str) -> Option<&Approval> {
        self.list.iter().find(|a| a.id == id)
    }

    /// Starts deciding `id` here; false when it's being decided already.
    pub fn start(&mut self, id: &str) -> bool {
        if self.deciding.iter().any(|x| x == id) {
            return false;
        }
        self.deciding.push(id.to_string());
        true
    }

    pub fn finish(&mut self, id: &str) {
        self.deciding.retain(|x| x != id);
    }
}

/// ApproveApproval's request: the card, in `ws`, with its signature.
pub fn approve_request(ws: &str, id: &str, signed: Value) -> Value {
    json!({"workspace": {"id": ws}, "approval": {"id": id}, "signed": signed})
}

/// DenyApproval's, GetApproval's: the card in `ws`.
pub fn card_request(ws: &str, id: &str) -> Value {
    json!({"workspace": {"id": ws}, "approval": {"id": id}})
}

// ---------------------------------------------------------------- devices

/// Let in or pinned: its signatures count (MyDevice.isIn).
pub fn is_in(d: &pb::Device) -> bool {
    d.state == pb::device::State::STATE_ROOT || d.state == pb::device::State::STATE_JOINED
}

pub fn is_waiting(d: &pb::Device) -> bool {
    d.state == pb::device::State::STATE_WAITING
}

/// A device's name as the list shows it.
pub fn device_name(d: &pb::Device) -> String {
    if d.label.trim().is_empty() { d.name.clone() } else { d.label.clone() }
}

/// "D8B2-…" as core and the nodes write fingerprints: uppercase, in fours (DeviceJoin.plain).
pub fn plain(fp: &str) -> String {
    let chars: Vec<char> = fp.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    chars.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

/// What Let in signs (DeviceJoin.joinPayload), beside the workspace, time and nonce, and no machine (a join holds on
/// every machine): its fingerprint, the key it registered and its name.
pub fn join_fields(d: &pb::Device) -> Vec<(&'static str, Value)> {
    vec![("op", json!("device.join")), ("device", json!(plain(&d.fingerprint))), ("key", json!(d.key)), ("name", json!(device_name(d)))]
}

/// What Remove signs for a device that's in (DeviceJoin.leavePayload).
pub fn leave_fields(d: &pb::Device) -> Vec<(&'static str, Value)> {
    vec![("op", json!("device.leave")), ("device", json!(plain(&d.fingerprint)))]
}

/// JoinDevice's and LeaveDevice's request.
pub fn device_request(id: &str, signed: Value) -> Value {
    json!({"device": {"id": id}, "signed": signed})
}

/// The let-in sheet's words in place of the device's card, if any (LetInSheet.words): gone, in already, or this Mac
/// isn't in itself.
pub fn let_in_words(id: &str, devices: &[pb::Device], loaded: bool) -> Option<String> {
    let Some(d) = devices.iter().find(|d| d.id == id) else {
        return Some(if loaded { "That device isn't on your list any more.".into() } else { "…".into() });
    };
    let name = device_name(d);
    if is_in(d) {
        return Some(format!("{name} is in."));
    }
    let this_is_in = devices.iter().any(|d| d.current && is_in(d));
    if !this_is_in {
        return Some(format!("This device isn't in itself, so it can't let {name} in. Let it in from another of yours that is."));
    }
    None
}

/// What the owner's check says Let in is for (TrustedDevices.swift: "let James's iPad in").
pub fn let_in_reason(d: &pb::Device) -> String {
    format!("let {} in", device_name(d))
}

/// What the owner's check says Remove is for.
pub fn remove_reason(d: &pb::Device) -> String {
    format!("remove {}", device_name(d))
}

/// The sign-in to end with a waiting device taken off (DeviceNetwork.signIn: `.signsOut`): its own app's, when it
/// isn't a machine's key, isn't this device and doesn't share this device's sign-in. None: nothing to sign out.
pub fn signs_out(d: &pb::Device, devices: &[pb::Device]) -> Option<String> {
    if d.kind == pb::device::Kind::KIND_MACHINE || d.current {
        return None;
    }
    let app = d.app.as_option().map(|a| a.id.clone()).filter(|a| !a.is_empty())?;
    let this = devices.iter().find(|x| x.current).and_then(|x| x.app.as_option().map(|a| a.id.clone()));
    (this.as_deref() != Some(app.as_str())).then_some(app)
}

/// Not mine's line when the device came off but its sign-in didn't (TrustedDevices.swift's remove).
pub fn still_signed_in(name: &str, why: &str) -> String {
    format!("{name} is removed but still signed in: {why} Sign it out under Apps signed in as you.")
}

/// The start of the line when core turns a Let in down.
pub const LET_IN_REFUSED: &str = "Couldn't let it in";
/// The start of the line when core turns Not mine down.
pub const NOT_MINE_REFUSED: &str = "Couldn't take it off your list";

// ---------------------------------------------------------------- canonical JSON

/// JSON as core hashes it: Python's `json.dumps(x, sort_keys=True, separators=(",", ":"), ensure_ascii=False)`, byte
/// for byte (Swift's CanonicalJSON).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Canon {
    Str(String),
    Int(i64),
    Bool(bool),
    Null,
    List(Vec<Canon>),
    Obj(BTreeMap<String, Canon>),
}

impl Canon {
    pub fn obj<const N: usize>(fields: [(&str, Canon); N]) -> Canon {
        Canon::Obj(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    pub fn text(&self) -> String {
        match self {
            Canon::Str(s) => quoted(s),
            Canon::Int(n) => n.to_string(),
            Canon::Bool(b) => (if *b { "true" } else { "false" }).to_string(),
            Canon::Null => "null".into(),
            Canon::List(l) => format!("[{}]", l.iter().map(Canon::text).collect::<Vec<_>>().join(",")),
            // a BTreeMap's keys are in byte order, which for UTF-8 is code-point order, as Python sorts them
            Canon::Obj(f) => format!("{{{}}}", f.iter().map(|(k, v)| format!("{}:{}", quoted(k), v.text())).collect::<Vec<_>>().join(",")),
        }
    }
}

/// Python's escapes with ensure_ascii off: `"` and `\`, \b \f \n \r \t, any other control character as \u00xx
/// (lowercase), everything else as it is.
pub fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------- the fixture's

/// The fixture board's cards and what was done to them: a command card (mac-m4, `pm post`), a read card (12 h) and an
/// upgrade card waiting, each with a hash that's its own (the upgrade's can't be checked here, so its Approve is off),
/// expiring ten minutes after the board is made. Approve and Deny change them at once, as core's answer would; the
/// owner's check is a test's to answer (`check`), and what it was asked is kept (`checks`), as Swift's keys-smoke
/// keeps `checksAsked`.
#[derive(Clone, Debug, Default)]
pub struct FixtureApprovals {
    pub kept: Kept,
    /// the owner's check's answer: None asks nothing (passes); Some(Err) is a cancel or a failure, in its words
    pub check: Option<Result<(), String>>,
    /// what the check was asked, in order
    pub checks: Vec<String>,
    /// the cards approved and denied, in order: (id, approved)
    pub decided: Vec<(String, bool)>,
    /// the devices let in or forgotten, in order: (id, let in)
    pub devices_done: Vec<(String, bool)>,
    /// what a write came to that the window shows as a line
    pub said: Vec<String>,
}

/// The fixture's cards' ids.
pub const FIXTURE_COMMAND: &str = "apr_12";
pub const FIXTURE_READ: &str = "apr_13";
pub const FIXTURE_UPGRADE: &str = "apr_14";

impl FixtureApprovals {
    /// Its three cards, made `made` (unix seconds), each open for ten minutes.
    pub fn new(made: i64) -> FixtureApprovals {
        let expires = written((made + 600, 0));
        let at = written((made, 0));
        let mut command = fixture_card(json!({"id": FIXTURE_COMMAND, "kind": "KIND_COMMAND", "machines": [{"name": "mac-m4"}],
            "askedBy": "mac-m4", "command": "pm post thr_28818 \"Release 19 is out\"", "summary": "Posts in Planning as you",
            "routes": [{"method": "POST", "path": "/v1/workspaces/*/threads/*/posts"}], "limit": 3, "state": "STATE_PENDING",
            "createdAt": at, "expiresAt": expires}));
        let mut read = fixture_card(json!({"id": FIXTURE_READ, "kind": "KIND_READ", "machines": [{"name": "jamess-macbook-air"}],
            "askedBy": "jamess-macbook-air", "command": "pm", "summary": "Reads the board as you while pm is open",
            "routes": [{"method": "GET", "path": "/v1/*"}], "limit": 0, "state": "STATE_PENDING", "createdAt": written((made - 30, 0)),
            "expiresAt": expires, "lasts": "43200s",
            "asker": {"command": "pm", "tty": "ttys004", "pid": 4242, "at": crate::iso(made - 31)}}));
        let upgrade = fixture_card(json!({"id": FIXTURE_UPGRADE, "kind": "KIND_UPGRADE", "machines": [{"name": "mac-m4"}],
            "askedBy": "pointman-ai/agent-scene", "command": "upgrade scene 1.2.0 → 1.3.0", "summary": "scene's new release asks for more",
            "routes": [], "limit": 0, "requestSha256": "0".repeat(64), "state": "STATE_PENDING", "createdAt": written((made - 60, 0)),
            "expiresAt": written((made + 86_400, 0)),
            "upgrade": {"profile": {"id": "scene"}, "fromVersion": "1.2.0", "toVersion": "1.3.0", "added": {"rules": ["Bash(ffmpeg:*)"]}},
            "plan": [{"method": "POST", "path": "/v1/workspaces/ws_1/extensions/scene:upgrade"}]}));
        // the command and read cards carry their own hash, as core's would
        command.request_sha256 = command.card_sha256().unwrap_or_default();
        read.request_sha256 = read.card_sha256().unwrap_or_default();
        let mut kept = Kept::default();
        kept.keep_all(vec![command, read, upgrade]);
        FixtureApprovals { kept, ..Default::default() }
    }

    /// The owner's check, as the test set it: Err stops before anything's signed.
    pub fn ask(&mut self, reason: &str) -> Result<(), String> {
        self.checks.push(reason.to_string());
        self.check.clone().unwrap_or(Ok(()))
    }

    /// Approve: refused in words when it can't be, else the owner's check, then approved at once (`now`).
    pub fn approve(&mut self, id: &str, now: f64) -> Result<(), String> {
        let a = self.kept.get(id).cloned().ok_or("That approval isn't here any more.")?;
        if let Some(why) = a.refusal(now) {
            return Err(why);
        }
        self.ask(&a.check_reason())?;
        let mut done = a;
        done.state = State::Approved;
        done.approved_at = Some(now);
        done.ends = Some(now + if done.is_read() { done.lasts.unwrap_or(0) as f64 } else { 120. });
        done.decided_by_device = Some("1A2B-3C4D-5E6F-7A8B".into());
        self.kept.decided_here.push(id.to_string());
        self.decided.push((id.to_string(), true));
        self.kept.keep(done);
        Ok(())
    }

    /// Your devices with what was done here: one let in is in (joined, by this Mac), one taken off is gone.
    pub fn devices(&self, mut list: Vec<pb::Device>) -> Vec<pb::Device> {
        for (id, let_in) in &self.devices_done {
            if *let_in {
                if let Some(d) = list.iter_mut().find(|d| &d.id == id) {
                    d.state = pb::device::State::STATE_JOINED.into();
                    d.approved_by = Some("1A2B-3C4D-5E6F-7A8B".into());
                }
            } else {
                list.retain(|d| &d.id != id);
            }
        }
        list
    }

    /// Let in: the sheet's words when it can't be (gone, in already, this Mac not in), else the owner's check, then
    /// in at once.
    pub fn let_in(&mut self, devices: &[pb::Device], id: &str) -> Result<(), String> {
        if let Some(why) = let_in_words(id, devices, true) {
            return Err(why);
        }
        let d = devices.iter().find(|d| d.id == id).ok_or("That device isn't on your list any more.")?;
        self.ask(&let_in_reason(d))?;
        self.devices_done.push((id.to_string(), true));
        Ok(())
    }

    /// Not mine: a waiting device off your list, after the owner's check (Swift's remove, which asks it too).
    pub fn not_mine(&mut self, devices: &[pb::Device], id: &str) -> Result<(), String> {
        let d = devices.iter().find(|d| d.id == id).ok_or("That device isn't on your list any more.")?;
        if is_in(d) {
            return Err(format!("{} is in: remove it in Settings › Account.", device_name(d)));
        }
        self.ask(&remove_reason(d))?;
        self.devices_done.push((id.to_string(), false));
        Ok(())
    }

    /// Remove (Settings › Account, VEL-105 step 2): the owner's check, then the device off your list, and those it let
    /// in with it, as core takes them out.
    pub fn remove(&mut self, devices: &[pb::Device], id: &str) -> Result<(), String> {
        let d = devices.iter().find(|d| d.id == id).ok_or("That device isn't on your list any more.")?;
        self.ask(&remove_reason(d))?;
        let with = crate::account::leaving_with(d, devices);
        self.devices_done.push((id.to_string(), false));
        self.devices_done.extend(with.iter().filter(|x| !x.current).map(|x| (x.id.clone(), false)));
        Ok(())
    }

    /// Deny: unsigned, no check; only an open card.
    pub fn deny(&mut self, id: &str, now: f64) -> Result<(), String> {
        let a = self.kept.get(id).cloned().ok_or("That approval isn't here any more.")?;
        if !a.is_open(now) {
            return Err(a.refusal(now).unwrap_or_else(|| format!("It's {} already.", a.state.word())));
        }
        let mut done = a;
        done.state = State::Denied;
        done.decided_by_device = Some("1A2B-3C4D-5E6F-7A8B".into());
        self.kept.decided_here.push(id.to_string());
        self.decided.push((id.to_string(), false));
        self.kept.keep(done);
        Ok(())
    }
}

fn fixture_card(v: Value) -> Approval {
    Approval::of(&crate::from::<pb::Approval>(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(v: Value) -> Approval {
        fixture_card(v)
    }

    const NOW: i64 = 1_763_060_000;

    fn command() -> Approval {
        card(json!({"id": "apr_1", "kind": "KIND_COMMAND", "machines": [{"name": "mac-m4"}], "askedBy": "mac-m4",
            "command": "pm post thr_1 \"héllo\"", "summary": "Posts as you", "routes": [{"method": "POST", "path": "/v1/workspaces/*/posts"}],
            "limit": 2, "requestSha256": "x", "state": "STATE_PENDING", "createdAt": "2025-11-13T18:53:20Z",
            "expiresAt": "2025-11-13T19:03:20.250Z"}))
    }

    /// The card's text is Python's json.dumps with sorted keys, `,` and `:`, and UTF-8 as it is: what core hashes
    /// (approvals.card_sha256). The expiry is written as core's `iso` writes it, milliseconds and all, from the
    /// timestamp core's typed API made of that same text.
    #[test]
    fn a_command_cards_text_is_cores_canonical_json() {
        let a = command();
        assert_eq!(a.expires_at, "2025-11-13T19:03:20.250Z");
        assert_eq!(
            a.card().unwrap().text(),
            r#"{"command":"pm post thr_1 \"héllo\"","expires_at":"2025-11-13T19:03:20.250Z","limit":2,"machine":"mac-m4","routes":[{"method":"POST","path":"/v1/workspaces/*/posts"}]}"#
        );
        // a whole second: core still writes its milliseconds
        let b = card(json!({"id": "apr_2", "kind": "KIND_COMMAND", "expiresAt": "2025-11-13T19:03:20Z", "state": "STATE_PENDING"}));
        assert_eq!(b.expires_at, "2025-11-13T19:03:20.000Z");
    }

    /// The hash is SHA-256 of that text, lowercase hex, and Approve works only when it's core's `request_sha256`;
    /// a card whose hash isn't the card's can't be approved, in Swift's words.
    #[test]
    fn approve_needs_the_cards_own_hash() {
        let mut a = command();
        let text = a.card().unwrap().text();
        let want: String = Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(a.card_sha256().as_deref(), Some(want.as_str()));
        let now = 1_763_060_100.;
        let before = a.expires.unwrap() - 10.;
        assert_eq!(a.refusal(before).as_deref(), Some(NOT_THIS_CARD), "core's hash isn't this card's");
        a.request_sha256 = want;
        assert_eq!(a.refusal(before), None, "the card core asks this device to sign");
        assert_eq!(a.refusal(a.expires.unwrap() + 1.).as_deref(), Some(EXPIRED), "out of time");
        a.state = State::Denied;
        assert_eq!(a.refusal(before).as_deref(), Some("It's denied already."));
        let _ = now;
    }

    /// A read card's hash covers its kind, how long it reads and what asked; one with no `lasts` is a kind this app
    /// can't sign. A setup or upgrade card is shown with Approve off, saying to approve it in the Pointman app.
    #[test]
    fn a_read_card_signs_its_lasts_and_asker_and_core_cards_wait_for_the_app() {
        let r = card(json!({"id": "apr_3", "kind": "KIND_READ", "machines": [{"name": "air"}], "command": "pm", "routes": [{"method": "GET", "path": "/v1/*"}],
            "limit": 0, "state": "STATE_PENDING", "expiresAt": "2025-11-13T19:03:20.000Z", "lasts": "43200s",
            "asker": {"command": "pm", "tty": "ttys004", "pid": 4242, "at": "2025-11-13T18:53:19Z"}}));
        assert_eq!(
            r.card().unwrap().text(),
            r#"{"asker":{"at":"2025-11-13T18:53:19Z","command":"pm","pid":4242,"tty":"ttys004"},"command":"pm","expires_at":"2025-11-13T19:03:20.000Z","kind":"read","lasts":43200,"limit":0,"machine":"air","routes":[{"method":"GET","path":"/v1/*"}]}"#
        );
        assert_eq!(r.check_reason(), "let air read as you for 12 h");
        assert_eq!(asker_line(r.asker.as_ref().unwrap()), "Asked by pm on ttys004 (pid 4242) at 18:53 UTC");
        let mut no_lasts = r.clone();
        no_lasts.lasts = None;
        assert!(no_lasts.card().is_none());
        assert_eq!(no_lasts.refusal(no_lasts.expires.unwrap() - 1.).as_deref(), Some(UPDATE_APP));
        let fx = FixtureApprovals::new(NOW);
        let up = fx.kept.get(FIXTURE_UPGRADE).unwrap();
        assert!(up.card().is_none());
        assert_eq!(up.refusal(NOW as f64).as_deref(), Some(IN_THE_APP));
        assert_eq!(up.upgrade.as_ref().map(|u| (u.profile.as_str(), u.to.as_str())), Some(("scene", "1.3.0")));
    }

    /// Python's escapes, no more: quotes, backslashes, the named controls, other controls as \u00xx, and `/` and
    /// non-ASCII as they are.
    #[test]
    fn strings_are_escaped_as_python_escapes_them() {
        assert_eq!(quoted("a\"b\\c/d\ne\tf\u{1}g é ✓"), "\"a\\\"b\\\\c/d\\ne\\tf\\u0001g é ✓\"");
    }

    /// The list as Swift keeps it: core's pending list replaces what's here except what this device decided; an
    /// event decided elsewhere takes a card off; an older answer never moves a card back; newest first.
    #[test]
    fn the_list_keeps_what_this_device_decided_and_drops_what_another_did() {
        let mut fx = FixtureApprovals::new(NOW);
        let now = NOW as f64;
        assert_eq!(fx.kept.shown(now).iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), vec![FIXTURE_COMMAND, FIXTURE_READ, FIXTURE_UPGRADE]);
        assert_eq!(fx.kept.waiting(now), 3);
        fx.approve(FIXTURE_COMMAND, now).unwrap();
        assert_eq!(fx.checks, vec!["let mac-m4 run pm post thr_28818 \"Release 19 is out\" as you".to_string()]);
        assert_eq!(fx.kept.waiting(now), 2, "the badge drops");
        assert!(fx.kept.shown(now).iter().any(|a| a.id == FIXTURE_COMMAND && a.state == State::Approved), "shown decided here");
        // core's list no longer has it pending: kept, as this device decided it
        let rest: Vec<Approval> = fx.kept.list.iter().filter(|a| a.id != FIXTURE_COMMAND).cloned().collect();
        fx.kept.keep_all(rest);
        assert!(fx.kept.get(FIXTURE_COMMAND).is_some());
        // the read card denied on another device: off the list
        let mut elsewhere = fx.kept.get(FIXTURE_READ).unwrap().clone();
        elsewhere.state = State::Denied;
        fx.kept.keep(elsewhere);
        assert!(fx.kept.get(FIXTURE_READ).is_none());
        // an older answer for the approved card: it stays approved
        let mut old = fx.kept.get(FIXTURE_COMMAND).unwrap().clone();
        old.state = State::Pending;
        fx.kept.keep(old);
        assert_eq!(fx.kept.get(FIXTURE_COMMAND).unwrap().state, State::Approved);
        fx.kept.dismiss(FIXTURE_COMMAND);
        assert!(fx.kept.get(FIXTURE_COMMAND).is_none(), "dismissed once read");
    }

    /// The owner's check comes before anything changes: cancelled, the card stays open and nothing's decided. Deny
    /// asks nothing.
    #[test]
    fn a_cancelled_owner_check_approves_nothing() {
        let mut fx = FixtureApprovals::new(NOW);
        let now = NOW as f64;
        fx.check = Some(Err("Cancelled.".into()));
        assert_eq!(fx.approve(FIXTURE_READ, now), Err("Cancelled.".into()));
        assert_eq!(fx.kept.get(FIXTURE_READ).unwrap().state, State::Pending);
        assert!(fx.decided.is_empty());
        fx.deny(FIXTURE_READ, now).unwrap();
        assert_eq!(fx.checks.len(), 1, "Deny asked nothing");
        assert_eq!(fx.decided, vec![(FIXTURE_READ.to_string(), false)]);
        assert!(fx.deny(FIXTURE_READ, now).is_err(), "decided already");
    }

    /// Let in and Not mine on the fixture: the owner's check first (cancelled: nothing changes), then the device is
    /// in or off the list; one that's in isn't Not mine's.
    #[test]
    fn let_in_and_not_mine_ask_the_owner_first() {
        let mut fx = FixtureApprovals::default();
        let list = |fx: &FixtureApprovals| fx.devices(crate::settings_fixture::devices());
        fx.check = Some(Err("Cancelled.".into()));
        assert_eq!(fx.let_in(&list(&fx), "dev_13"), Err("Cancelled.".into()));
        assert!(is_waiting(list(&fx).iter().find(|d| d.id == "dev_13").unwrap()), "still waiting");
        fx.check = None;
        fx.let_in(&list(&fx), "dev_13").unwrap();
        assert!(is_in(list(&fx).iter().find(|d| d.id == "dev_13").unwrap()));
        assert_eq!(fx.checks, vec!["let James's iPad in".to_string(), "let James's iPad in".to_string()]);
        assert!(fx.not_mine(&list(&fx), "dev_13").unwrap_err().contains("is in"));
        assert!(fx.let_in(&list(&fx), "dev_13").unwrap_err().ends_with("is in."));
        let mut fx = FixtureApprovals::default();
        fx.not_mine(&list(&fx), "dev_13").unwrap();
        assert!(list(&fx).iter().all(|d| d.id != "dev_13"));
        assert_eq!(fx.checks, vec!["remove James's iPad".to_string()]);
    }

    /// A banner for each approval or waiting device new since the last look; none on the first look or with banners
    /// off, and one already announced isn't again.
    #[test]
    fn asks_banner_once_each_and_never_on_the_first_look() {
        let mut n = crate::notify::Notified::default();
        let one = vec![("approval-apr_1".to_string(), "mac-m4 asks to act as you".to_string(), "Posts as you".to_string())];
        assert!(n.asks(&one, true).is_empty(), "the first look only remembers");
        let mut two = one.clone();
        two.push(("device-dev_13".into(), "Let James's iPad in?".into(), "x".into()));
        let b = n.asks(&two, true);
        assert_eq!(b.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), vec!["device-dev_13"]);
        assert_eq!(b[0].title, "Let James's iPad in?");
        assert!(n.asks(&two, true).is_empty(), "announced already");
        let mut three = two.clone();
        three.push(("approval-apr_2".into(), "t".into(), "b".into()));
        assert!(n.asks(&three, false).is_empty(), "banners off: remembered, not shown");
        assert!(n.asks(&three, true).is_empty());
    }

    /// Swift's words for the clock, a read card's span and a decided card's outcome.
    #[test]
    fn the_cards_words_are_swifts() {
        assert_eq!((clock(581), clock(86_381)), ("9:41".to_string(), "23:59:41".to_string()));
        assert_eq!((span(43_200), span(600), span(5400), span(45), span(0)), ("12 h".into(), "10 min".into(), "1 h 30 min".into(), "45 s".into(), "0 s".into()));
        assert_eq!(read_only(43_200), "Read-only, for 12 h once approved");
        let mut a = command();
        a.state = State::Approved;
        a.ends = Some(0.);
        a.calls = vec![Call { method: "POST".into(), path: "/x".into(), status: Some(200), at: 0. }, Call { method: "POST".into(), path: "/y".into(), status: None, at: 0. }];
        assert_eq!(a.outcome(&|_| "20:40".into()), "Approved: running as you until 20:40 · 1 call ran, 1 running");
        a.state = State::Denied;
        assert_eq!(a.outcome(&|_| String::new()), "Denied: nothing ran on mac-m4", "what happened, and to whom");
        assert_eq!(a.routes_line(), "1 route, up to 2 calls");
    }

    /// Let in signs device.join with the waiting device's fingerprint (uppercase, in fours), key and name; the sheet
    /// says so in place of the card when it's gone, in already, or this Mac isn't in.
    #[test]
    fn letting_a_device_in_signs_its_join_and_the_sheet_words_the_rest() {
        let devices = crate::settings_fixture::devices();
        let ipad = devices.iter().find(|d| d.id == "dev_13").unwrap();
        assert!(is_waiting(ipad));
        let f = join_fields(ipad);
        assert_eq!(f[0], ("op", json!("device.join")));
        assert_eq!(f[1], ("device", json!("C0FF-EE12-3456-7890")));
        assert_eq!(f[3], ("name", json!("James's iPad")));
        assert_eq!(plain("c0ffee1234567890"), "C0FF-EE12-3456-7890");
        assert_eq!(let_in_words("dev_13", &devices, true), None, "this Mac is in: the card");
        assert_eq!(let_in_words("dev_99", &devices, true).as_deref(), Some("That device isn't on your list any more."));
        assert_eq!(let_in_words("dev_12", &devices, true).as_deref(), Some("James's iPhone is in."));
        let mut not_in = devices.clone();
        for d in not_in.iter_mut().filter(|d| d.current) {
            d.state = pb::device::State::STATE_WAITING.into();
        }
        assert!(let_in_words("dev_13", &not_in, true).unwrap().starts_with("This device isn't in itself"));
        assert_eq!(let_in_reason(ipad), "let James's iPad in");
    }
}
