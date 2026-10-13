//! OSC 7501, the program status protocol (revision 0.4, https://www.superlogical.com/rex/docs/build/program-status;
//! Mitchell Hashimoto's https://mitchellh.com/writing/program-status-osc7501), in the node's own terminals: a
//! program in a shell the apps opened says what it's doing (idle, working, done, blocked on a person, failed) and
//! why, and the node keeps a record of it, one per id, as a terminal does. Blocked, failed and done records are
//! what "Needs you" shows (terminals.rs raises them as needs, `terminals/<term>/…`).
//!
//! - **Reading:** [`Scanner`] takes the PTY's output as it comes, a chunk at a time (a sequence can be split
//!   across reads), and finds `ESC ] 7501 ; … ST` (ST is `ESC \` or BEL), `ESC ] 133 ; A` (a new shell prompt)
//!   and `ESC c` (a full reset). Other OSCs are skipped without being kept, whatever their size.
//! - **A report** is `key=value` pairs separated by `:`. A malformed pair is skipped; unknown keys are ignored; a
//!   repeated key's last value wins. A report with no `state` or one it doesn't know, or whose `id` doesn't fit
//!   the grammar, is ignored. One that breaks a limit (4096 bytes whole, a key over 16, `msg` over 2732 encoded or
//!   2048 decoded, `title` over 256 or 192, `app` over 32, `id` over 128 bytes, 32 a segment or 8 deep), whose
//!   base64 doesn't decode to UTF-8, or whose text has a control character, is discarded whole, before any
//!   record is touched.
//! - **Records** ([`Records`]): each report replaces its record whole; `clear` removes the record and every one
//!   beneath it (no id: all of them). At most [`MAX_RECORDS`]; past that the least recently updated goes. A new
//!   shell prompt or the program's exit drops working and blocked records; a full reset drops every one. Done
//!   and error records stay until replaced or cleared, or the terminal closes.
//! - **Feature detection:** `OSC 7501 ; ?` is answered `OSC 7501 ; ? ST` (the standard states and kinds, so
//!   no lists), with the terminator the query used. Nothing from a report is ever written back.
//! - Text from a report is untrusted: never markup, never a control character, and what's shown says which
//!   terminal it came from.

use std::collections::HashMap;

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use serde::{Deserialize, Serialize};

/// The whole sequence, OSC through ST, at most.
pub const MAX_SEQUENCE: usize = 4096;
pub const MAX_KEY: usize = 16;
pub const MAX_MSG_ENCODED: usize = 2732;
pub const MAX_MSG: usize = 2048;
pub const MAX_TITLE_ENCODED: usize = 256;
pub const MAX_TITLE: usize = 192;
pub const MAX_APP: usize = 32;
pub const MAX_ID: usize = 128;
pub const MAX_SEGMENT: usize = 32;
pub const MAX_DEPTH: usize = 8;
/// Records a terminal keeps, at most.
pub const MAX_RECORDS: usize = 256;

/// The feature detection reply's body: a supporting terminal says `?` (with no lists: exactly the standard
/// states and kinds).
pub const QUERY_REPLY: &[u8] = b"\x1b]7501;?";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Working => "working",
            State::Done => "done",
            State::Blocked => "blocked",
            State::Error => "error",
        }
    }

    /// Blocked, failed or done: something for a person.
    pub fn is_need(self) -> bool {
        matches!(self, State::Blocked | State::Error | State::Done)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Permission,
    Question,
    Auth,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Permission => "permission",
            Kind::Question => "question",
            Kind::Auth => "auth",
        }
    }
}

/// One report, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// None: the root record.
    pub id: Option<String>,
    /// None: `clear`.
    pub state: Option<State>,
    pub kind: Option<Kind>,
    pub progress: Option<u8>,
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
}

/// What a sequence's body says.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Query,
    Report(Report),
    /// Not applied, and why (for a debug log; never what it said).
    Ignored(&'static str),
}

/// `[A-Za-z0-9_.+-]`
fn id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-')
}

/// `[A-Za-z0-9_.,+/=-]`
fn value_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b',' | b'+' | b'/' | b'=' | b'-')
}

/// A control character as the spec counts them: C0, DEL and C1.
fn control(c: char) -> bool {
    matches!(c as u32, 0..=0x1f | 0x7f | 0x80..=0x9f)
}

/// An id: segments of `[A-Za-z0-9_.+-]{1,32}` joined by `/`, at most 128 bytes and 8 deep, and none of them `.`
/// or `..` (they'd be lost from a record's URL, so the board takes none: ignored here, not dropped later). Err(true)
/// when it breaks a limit (the report is discarded), Err(false) when it doesn't fit the grammar (ignored).
fn check_id(v: &str) -> Result<(), bool> {
    if v.len() > MAX_ID {
        return Err(true);
    }
    let segments: Vec<&str> = v.split('/').collect();
    if segments.len() > MAX_DEPTH {
        return Err(true);
    }
    for s in &segments {
        if s.len() > MAX_SEGMENT {
            return Err(true);
        }
        if s.is_empty() || *s == "." || *s == ".." || !s.bytes().all(id_byte) {
            return Err(false);
        }
    }
    Ok(())
}

/// Free text (`msg`, `title`): standard base64 of UTF-8, padding optional, with no control characters.
fn text(v: &str, max_encoded: usize, max: usize) -> Result<String, &'static str> {
    if v.len() > max_encoded {
        return Err("text over its encoded limit");
    }
    let bytes =
        STANDARD.decode(v).or_else(|_| STANDARD_NO_PAD.decode(v.trim_end_matches('='))).map_err(|_| "bad base64")?;
    if bytes.len() > max {
        return Err("text over its limit");
    }
    let s = String::from_utf8(bytes).map_err(|_| "text isn't UTF-8")?;
    if s.chars().any(control) {
        return Err("a control character in text");
    }
    Ok(s)
}

/// A sequence's body: what follows `7501;`, up to ST.
pub fn parse_body(body: &[u8]) -> Parsed {
    let Ok(body) = std::str::from_utf8(body) else {
        // the value set is ASCII: a byte outside it makes its pair malformed; the pairs that are left still count
        return parse_body(&body.iter().map(|&b| if b.is_ascii() { b } else { 0 }).collect::<Vec<u8>>());
    };
    let trimmed = body.trim();
    if trimmed == "?" || trimmed.strip_prefix('?').is_some_and(|r| r.trim_start().starts_with(':')) {
        return Parsed::Query;
    }
    let mut pairs: HashMap<&str, &str> = HashMap::new();
    for pair in body.split(':') {
        let Some((k, v)) = pair.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_lowercase()) || !v.bytes().all(value_byte) {
            if k == "id" {
                // an id with a byte outside the value set: skipping the pair would leave the report for the root
                // record, which the spec keeps a malformed id from overwriting
                return Parsed::Ignored("an id that doesn't fit the grammar");
            }
            continue; // malformed: skipped, the rest still count
        }
        if k.len() > MAX_KEY {
            return Parsed::Ignored("a key over 16 bytes");
        }
        pairs.insert(k, v); // the last wins
    }
    // every limit is checked before anything is taken
    let state = match pairs.get("state").copied() {
        Some("idle") => Some(State::Idle),
        Some("working") => Some(State::Working),
        Some("done") => Some(State::Done),
        Some("blocked") => Some(State::Blocked),
        Some("error") => Some(State::Error),
        Some("clear") => None,
        Some(_) => return Parsed::Ignored("a state it doesn't know"),
        None => return Parsed::Ignored("no state"),
    };
    let id = match pairs.get("id") {
        Some(v) => match check_id(v) {
            Ok(()) => Some(v.to_string()),
            Err(true) => return Parsed::Ignored("an id over its limits"),
            Err(false) => return Parsed::Ignored("an id that doesn't fit the grammar"),
        },
        None => None,
    };
    let app = match pairs.get("app") {
        Some(v) if v.len() > MAX_APP => return Parsed::Ignored("an app over 32 bytes"),
        Some(v) if !v.is_empty() && v.bytes().all(id_byte) => Some(v.to_string()),
        _ => None, // outside the set: absent
    };
    let msg = match pairs.get("msg") {
        Some(v) => match text(v, MAX_MSG_ENCODED, MAX_MSG) {
            Ok(t) => Some(t),
            Err(why) => return Parsed::Ignored(why),
        },
        None => None,
    };
    let title = match pairs.get("title") {
        Some(v) => match text(v, MAX_TITLE_ENCODED, MAX_TITLE) {
            Ok(t) => Some(t),
            Err(why) => return Parsed::Ignored(why),
        },
        None => None,
    };
    let kind = match (state, pairs.get("kind").copied()) {
        (Some(State::Blocked), Some("permission")) => Some(Kind::Permission),
        (Some(State::Blocked), Some("question")) => Some(Kind::Question),
        (Some(State::Blocked), Some("auth")) => Some(Kind::Auth),
        _ => None,
    };
    let progress = match state {
        Some(State::Working | State::Blocked) => pairs
            .get("progress")
            .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|p| p.parse::<u32>().ok())
            .filter(|p| *p <= 100)
            .map(|p| p as u8),
        _ => None,
    };
    Parsed::Report(Report { id, state, kind, progress, app, title, msg })
}

// ------------------------------------------------------------------------------- the scanner

/// Something found in a terminal's output.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// An OSC 7501's body, and whether it ended with BEL (the reply to a query ends the same way).
    Status { body: Vec<u8>, bel: bool },
    /// `OSC 133 ; A`: a new shell prompt.
    Prompt,
    /// `ESC c` (RIS).
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
enum Mode {
    #[default]
    Ground,
    Esc,
    /// In an OSC: its first bytes, until it's known whether it's one of ours.
    Head,
    /// In one of ours, kept.
    Keep,
    /// In anyone else's (or one of ours past the limit), not kept.
    Skip,
}

/// Finds OSC 7501, OSC 133 A and RIS in a terminal's output, across reads.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Scanner {
    mode: Mode,
    /// ESC seen inside an OSC (an ST may follow).
    esc: bool,
    buf: Vec<u8>,
    /// Bytes of this OSC so far, from `ESC ]`.
    len: usize,
    /// Kept, and over the limit by the end: discarded.
    over: bool,
}

const OURS: &[u8] = b"7501;";
const PROMPT: &[u8] = b"133;A";

impl Scanner {
    /// Partway into something it reads (an ESC, an OSC of its own or one it hasn't told yet, or a prompt's
    /// `133;A` waiting for its end), which a node after this one must carry on from: never partway through
    /// anyone else's OSC, which it only skips (ss-oai, thread 7940 [9368]).
    pub fn midway(&self) -> bool {
        matches!(self.mode, Mode::Esc | Mode::Head | Mode::Keep) || self.mode == Mode::Skip && self.buf == PROMPT
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Found> {
        let mut out = Vec::new();
        for &b in bytes {
            self.step(b, &mut out);
        }
        out
    }

    fn start_osc(&mut self) {
        self.mode = Mode::Head;
        self.esc = false;
        self.buf.clear();
        self.len = 2;
        self.over = false;
    }

    fn step(&mut self, b: u8, out: &mut Vec<Found>) {
        match self.mode {
            Mode::Ground => {
                if b == 0x1b {
                    self.mode = Mode::Esc;
                }
            }
            Mode::Esc => match b {
                b']' => self.start_osc(),
                b'c' => {
                    out.push(Found::Reset);
                    self.mode = Mode::Ground;
                }
                0x1b => {}
                _ => self.mode = Mode::Ground,
            },
            Mode::Head | Mode::Keep | Mode::Skip => {
                if self.esc {
                    self.esc = false;
                    if b == b'\\' {
                        self.len += 2;
                        self.end(false, out);
                    } else {
                        // an ESC that isn't ST ends the OSC unfinished and starts something else
                        self.mode = Mode::Esc;
                        self.step(b, out);
                    }
                    return;
                }
                match b {
                    0x07 => {
                        self.len += 1;
                        self.end(true, out);
                    }
                    0x1b => self.esc = true,
                    0x18 | 0x1a => self.mode = Mode::Ground, // CAN, SUB: cancelled
                    _ => {
                        self.len += 1;
                        self.take(b);
                    }
                }
            }
        }
    }

    fn take(&mut self, b: u8) {
        match self.mode {
            Mode::Head => {
                self.buf.push(b);
                let n = self.buf.len();
                let ours = n <= OURS.len() && self.buf[..] == OURS[..n];
                let prompt = n <= PROMPT.len() && self.buf[..] == PROMPT[..n];
                if n == OURS.len() && ours {
                    self.buf.clear();
                    self.mode = Mode::Keep;
                } else if !ours && !prompt {
                    self.mode = Mode::Skip;
                } else if n == PROMPT.len() && prompt {
                    // `133;A` and maybe options after it: the prompt's start, whatever follows
                    self.mode = Mode::Skip;
                    self.buf = PROMPT.to_vec();
                }
            }
            Mode::Keep => {
                if self.len + 1 > MAX_SEQUENCE {
                    // past the limit (with the shortest ST still to come): discarded whole, not kept
                    self.over = true;
                    self.buf.clear();
                    self.mode = Mode::Skip;
                } else {
                    self.buf.push(b);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, bel: bool, out: &mut Vec<Found>) {
        match self.mode {
            Mode::Keep if !self.over && self.len <= MAX_SEQUENCE => {
                out.push(Found::Status { body: std::mem::take(&mut self.buf), bel });
            }
            Mode::Skip if self.buf == PROMPT => out.push(Found::Prompt),
            Mode::Head if self.buf == PROMPT => out.push(Found::Prompt),
            _ => {}
        }
        self.buf.clear();
        self.mode = Mode::Ground;
    }
}

/// The reply to a query, ended as the query was.
pub fn query_reply(bel: bool) -> Vec<u8> {
    let mut r = QUERY_REPLY.to_vec();
    r.extend_from_slice(if bel { b"\x07" } else { b"\x1b\\" });
    r
}

// ------------------------------------------------------------------------------- records

/// A record: exactly the keys of the last report that used its id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub state: State,
    pub kind: Option<Kind>,
    pub progress: Option<u8>,
    pub app: Option<String>,
    pub title: Option<String>,
    pub msg: Option<String>,
    /// When it was last updated, as a count (the least recent goes first past the cap).
    touched: u64,
}

/// A terminal's records, by id ("" is the root).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Records {
    map: HashMap<String, Record>,
    clock: u64,
}

impl Records {
    #[cfg(test)]
    pub fn get(&self, id: &str) -> Option<&Record> {
        self.map.get(id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// A report, applied.
    pub fn apply(&mut self, r: Report) {
        let id = r.id.unwrap_or_default();
        let Some(state) = r.state else {
            // clear: the record and every one beneath it; with no id, every record
            if id.is_empty() {
                self.map.clear();
            } else {
                let under = format!("{id}/");
                self.map.retain(|k, _| *k != id && !k.starts_with(&under));
            }
            return;
        };
        self.clock += 1;
        if !self.map.contains_key(&id) && self.map.len() >= MAX_RECORDS {
            if let Some(oldest) = self.map.iter().min_by_key(|(_, r)| r.touched).map(|(k, _)| k.clone()) {
                self.map.remove(&oldest);
            }
        }
        let rec = Record {
            state,
            kind: r.kind,
            progress: r.progress,
            app: r.app,
            title: r.title,
            msg: r.msg,
            touched: self.clock,
        };
        self.map.insert(id, rec);
    }

    /// A new shell prompt, or the program's exit: working and blocked records go.
    pub fn program_ended(&mut self) {
        self.map.retain(|_, r| !matches!(r.state, State::Working | State::Blocked));
    }

    /// A full reset: every record goes.
    pub fn reset(&mut self) {
        self.map.clear();
    }

    /// The app a record shows: its own, else its nearest ancestor's that has one.
    pub fn app_of(&self, id: &str) -> Option<&str> {
        let mut at = id.to_string();
        loop {
            if let Some(app) = self.map.get(&at).and_then(|r| r.app.as_deref()) {
                return Some(app);
            }
            if at.is_empty() {
                return None;
            }
            at = at.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default();
        }
    }

    /// Blocked, failed and done records, by id: what a person may need to see.
    pub fn needs(&self) -> Vec<(&str, &Record)> {
        let mut v: Vec<(&str, &Record)> =
            self.map.iter().filter(|(_, r)| r.state.is_need()).map(|(k, r)| (k.as_str(), r)).collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        v
    }
}

/// A terminal's status: its scanner and records together. `feed` takes output and says whether the records
/// changed, and the query replies to write back.
#[derive(Debug, Default)]
pub struct Tracker {
    scanner: Scanner,
    pub records: Records,
    /// How far into the terminal's output it has read: output a keeper replays to a new node (what the last
    /// one never acked) is read only from here, so nothing in it is applied or answered twice.
    pub read_to: u64,
}

/// What a terminal's tracker keeps across a node's restart (its keeper keeps the shell): its records, how far
/// it had read, and where its scanner was if that was partway into a sequence (ss-oai, thread 7940 [9361]: the
/// start of one already acked can't be replayed).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Kept {
    pub records: Records,
    pub read_to: u64,
    #[serde(default)]
    scanner: Scanner,
}

/// What some output did.
#[derive(Debug, Default, PartialEq)]
pub struct Fed {
    pub changed: bool,
    /// Bytes to write back to the program (feature detection replies), in order.
    pub replies: Vec<Vec<u8>>,
    /// Reports not applied, and why.
    pub ignored: Vec<&'static str>,
}

impl Tracker {
    /// What to keep of it.
    pub fn kept(&self) -> Kept {
        Kept { records: self.records.clone(), read_to: self.read_to, scanner: self.scanner.clone() }
    }

    /// One a node before this one kept.
    pub fn from_kept(k: Kept) -> Tracker {
        Tracker { scanner: k.scanner, records: k.records, read_to: k.read_to }
    }

    /// Partway into a sequence: what's kept must say where.
    pub fn midway(&self) -> bool {
        self.scanner.midway()
    }

    /// Output at `at` in the terminal's stream: only what's past what it has read.
    pub fn feed_at(&mut self, at: u64, bytes: &[u8]) -> Fed {
        let end = at + bytes.len() as u64;
        if end <= self.read_to {
            return Fed::default();
        }
        let skip = self.read_to.saturating_sub(at) as usize;
        self.read_to = end;
        self.feed(&bytes[skip..])
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Fed {
        let mut fed = Fed::default();
        for found in self.scanner.feed(bytes) {
            match found {
                Found::Status { body, bel } => match parse_body(&body) {
                    Parsed::Query => fed.replies.push(query_reply(bel)),
                    Parsed::Report(r) => {
                        self.records.apply(r);
                        fed.changed = true;
                    }
                    Parsed::Ignored(why) => fed.ignored.push(why),
                },
                Found::Prompt => {
                    let before = self.records.len();
                    self.records.program_ended();
                    fed.changed |= self.records.len() != before;
                }
                Found::Reset => {
                    fed.changed |= !self.records.is_empty();
                    self.records.reset();
                }
            }
        }
        fed
    }

    /// The program (the shell) exited: working and blocked records go.
    pub fn exited(&mut self) -> bool {
        let before = self.records.len();
        self.records.program_ended();
        self.records.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> String {
        STANDARD.encode(s)
    }

    fn report(body: &str) -> Report {
        match parse_body(body.as_bytes()) {
            Parsed::Report(r) => r,
            other => panic!("{body}: {other:?}"),
        }
    }

    fn ignored(body: &str) -> &'static str {
        match parse_body(body.as_bytes()) {
            Parsed::Ignored(why) => why,
            other => panic!("{body}: {other:?}"),
        }
    }

    /// The spec's opening example: Terraform waiting for the apply's approval.
    #[test]
    fn the_terraform_example() {
        let r = report(
            "state=blocked:kind=permission:app=terraform:msg=QXBwbHkgMyB0byBhZGQsIDEgdG8gY2hhbmdlLCAwIHRvIGRlc3Ryb3k/",
        );
        assert_eq!(r.state, Some(State::Blocked));
        assert_eq!(r.kind, Some(Kind::Permission));
        assert_eq!(r.app.as_deref(), Some("terraform"));
        assert_eq!(r.msg.as_deref(), Some("Apply 3 to add, 1 to change, 0 to destroy?"));
        assert_eq!(r.id, None);
    }

    /// "One program": brew working, blocked on a password, working, done; every report repeats app.
    #[test]
    fn one_program() {
        let mut t = Tracker::default();
        let seq = [
            "\x1b]7501;state=working:app=brew:msg=SW5zdGFsbGluZyB1cGRhdGVz\x1b\\",
            "\x1b]7501;state=blocked:kind=auth:app=brew:msg=UGFzc3dvcmQgcmVxdWlyZWQgdG8gaW5zdGFsbCB1cGRhdGVz\x07",
        ];
        assert!(t.feed(seq[0].as_bytes()).changed);
        assert_eq!(t.records.get("").unwrap().msg.as_deref(), Some("Installing updates"));
        t.feed(seq[1].as_bytes());
        let root = t.records.get("").unwrap();
        assert_eq!((root.state, root.kind), (State::Blocked, Some(Kind::Auth)));
        assert_eq!(root.msg.as_deref(), Some("Password required to install updates"));
        assert_eq!(t.records.needs().len(), 1);
        t.feed(b"\x1b]7501;state=working:app=brew:msg=SW5zdGFsbGluZyB1cGRhdGVz\x1b\\");
        assert!(t.records.needs().is_empty(), "working isn't a need");
        t.feed(b"\x1b]7501;state=done:app=brew:msg=VXBncmFkZWQgMTIgcGFja2FnZXM=\x1b\\");
        assert_eq!(t.records.get("").unwrap().msg.as_deref(), Some("Upgraded 12 packages"));
        // the done record survives the shell prompt that follows
        t.feed(b"\x1b]133;A\x07$ ");
        assert_eq!(t.records.get("").unwrap().state, State::Done);
        // a report replaces the record whole: a key missing is missing afterwards
        t.feed(b"\x1b]7501;state=idle\x07");
        assert_eq!(t.records.get("").unwrap().app, None);
    }

    /// "Several records": the regions take app=deploy from the root; while eu-west is blocked the root still
    /// says working; clears remove them.
    #[test]
    fn several_records() {
        let mut t = Tracker::default();
        let lines = [
            "state=working:app=deploy:msg=RGVwbG95aW5nIHYyLjQuMQ==",
            "state=working:id=us-east:title=VVMgRWFzdA==:progress=40:msg=UHVzaGluZyBpbWFnZQ==",
            "state=blocked:kind=permission:id=eu-west:title=RVUgV2VzdA==:msg=QXBwcm92ZSBkZXBsb3kgdG8gZXUtd2VzdCAocHJvZHVjdGlvbik/",
        ];
        for l in lines {
            t.feed(format!("\x1b]7501;{l}\x1b\\").as_bytes());
        }
        assert_eq!(t.records.get("").unwrap().state, State::Working);
        assert_eq!(t.records.get("us-east").unwrap().progress, Some(40));
        let eu = t.records.get("eu-west").unwrap();
        assert_eq!(eu.title.as_deref(), Some("EU West"));
        assert_eq!(eu.msg.as_deref(), Some("Approve deploy to eu-west (production)?"));
        assert_eq!(t.records.app_of("eu-west"), Some("deploy"), "app from the nearest ancestor");
        assert_eq!(t.records.needs().iter().map(|(k, _)| *k).collect::<Vec<_>>(), vec!["eu-west"]);
        t.feed(b"\x1b]7501;state=done:id=us-east:title=VVMgRWFzdA==:msg=SGVhbHRoeQ==\x1b\\");
        assert_eq!(t.records.needs().len(), 2);
        t.feed(b"\x1b]7501;state=clear:id=us-east\x1b\\\x1b]7501;state=clear:id=eu-west\x1b\\");
        assert!(t.records.get("us-east").is_none() && t.records.get("eu-west").is_none());
        t.feed(b"\x1b]7501;state=done:app=deploy:msg=RGVwbG95ZWQgdG8gMyByZWdpb25z\x1b\\");
        assert_eq!(t.records.get("").unwrap().msg.as_deref(), Some("Deployed to 3 regions"));
        assert_eq!(t.records.len(), 1);
    }

    /// The spec's shell function, as bash's printf writes it.
    #[test]
    fn the_shell_function() {
        let mut t = Tracker::default();
        let out = format!("\x1b]7501;state=working:msg={}\x1b\\", b64("Syncing photos"));
        t.feed(out.as_bytes());
        assert_eq!(t.records.get("").unwrap().msg.as_deref(), Some("Syncing photos"));
        t.feed(format!("\x1b]7501;state=error:msg={}\x1b\\", b64("rsync failed")).as_bytes());
        let root = t.records.get("").unwrap();
        assert_eq!((root.state, root.msg.as_deref()), (State::Error, Some("rsync failed")));
        // an error survives the program's end
        assert!(!t.exited());
        assert_eq!(t.records.needs().len(), 1);
    }

    #[test]
    fn clear_removes_beneath_and_root_clear_removes_all() {
        let mut t = Tracker::default();
        for id in ["build", "build/test", "build/test/unit", "builder", "lint"] {
            t.feed(format!("\x1b]7501;state=working:id={id}\x07").as_bytes());
        }
        t.feed(b"\x1b]7501;state=clear:id=build\x07");
        let mut left: Vec<&str> = t.records.map.keys().map(String::as_str).collect();
        left.sort();
        assert_eq!(left, vec!["builder", "lint"], "build/ and beneath, not builder");
        t.feed(b"\x1b]7501;state=clear\x07");
        assert!(t.records.is_empty());
    }

    #[test]
    fn pairs_malformed_unknown_repeated_and_whitespace() {
        // a malformed pair is skipped and the rest still processed; unknown keys ignored; the last value wins
        let r = report(" state = working : nonsense : Bad=x : msg=!!! : future=1 : app=a : app=b : =x ");
        assert_eq!((r.state, r.app.as_deref(), r.msg.as_deref()), (Some(State::Working), Some("b"), None));
        // a value with `;` in it (outside the set) is a malformed pair
        let r = report("state=idle:app=x;y");
        assert_eq!(r.app, None);
        // kind only with blocked; progress only with working or blocked, 0..=100
        let r = report("state=idle:kind=permission:progress=50");
        assert_eq!((r.kind, r.progress), (None, None));
        let r = report("state=blocked:kind=nope:progress=101");
        assert_eq!((r.kind, r.progress), (None, None));
        assert_eq!(report("state=working:progress=100").progress, Some(100));
        assert_eq!(report("state=working:progress=4.5").progress, None);
        assert_eq!(report("state=blocked:kind=question:progress=0").progress, Some(0));
        // app outside its set: absent
        assert_eq!(report("state=idle:app=").app, None);
        assert_eq!(report("state=idle:app=claude-code").app.as_deref(), Some("claude-code"));
    }

    #[test]
    fn states_ids_and_limits() {
        assert_eq!(ignored("app=x"), "no state");
        assert_eq!(ignored("state=paused"), "a state it doesn't know");
        assert_eq!(
            parse_body(b"state=clear"),
            Parsed::Report(Report {
                id: None,
                state: None,
                kind: None,
                progress: None,
                app: None,
                title: None,
                msg: None
            })
        );
        // ids: the grammar, else ignored (never the root)
        assert_eq!(report("state=idle:id=a/b.c/d+e_f-g").id.as_deref(), Some("a/b.c/d+e_f-g"));
        assert_eq!(report("state=idle:id=.a/b..").id.as_deref(), Some(".a/b.."), "dots inside a segment are fine");
        for bad in ["id=", "id=a//b", "id=/a", "id=a/", "id=a b", "id=..", "id=.", "id=a/./b", "id=a/../b"] {
            assert!(matches!(parse_body(format!("state=idle:{bad}").as_bytes()), Parsed::Ignored(_)), "{bad}");
        }
        assert_eq!(ignored(&format!("state=idle:id={}", "a".repeat(33))), "an id over its limits");
        assert_eq!(ignored(&format!("state=idle:id={}", ["a"; 9].join("/"))), "an id over its limits");
        assert!(matches!(parse_body(format!("state=idle:id={}", ["a"; 8].join("/")).as_bytes()), Parsed::Report(_)));
        assert_eq!(ignored(&format!("state=idle:id={}", ["abcdefghijklmnop"; 8].join("/"))), "an id over its limits");
        // keys: [a-z]+ at most 16 bytes; a longer one breaks a limit
        assert_eq!(ignored(&format!("state=idle:{}=1", "k".repeat(17))), "a key over 16 bytes");
        assert!(matches!(parse_body(format!("state=idle:{}=1", "k".repeat(16)).as_bytes()), Parsed::Report(_)));
        // app over 32 bytes breaks a limit
        assert_eq!(ignored(&format!("state=idle:app={}", "a".repeat(33))), "an app over 32 bytes");
    }

    /// A sequence split across a node's restart, at every byte (ss-oai, thread 7940 [9361]): the next node carries
    /// on from where the last one's scanner was, so the clear still clears.
    #[test]
    fn a_sequence_split_across_a_restart_still_counts() {
        let seq = b"\x1b]7501;state=clear:id=x\x07";
        for k in 0..=seq.len() {
            let mut t = Tracker::default();
            t.feed_at(0, b"\x1b]7501;state=blocked:id=x\x07");
            let start = t.read_to;
            t.feed_at(start, &seq[..k]);
            let kept = serde_json::to_vec(&t.kept()).unwrap();
            let mut next = Tracker::from_kept(serde_json::from_slice(&kept).unwrap());
            next.feed_at(start + k as u64, &seq[k..]);
            assert!(next.records.is_empty(), "split at {k}: {:?}", next.records);
        }
        // a prompt's mark split the same way still ends what was blocked, with either ending
        for mark in [&b"\x1b]133;A\x07"[..], &b"\x1b]133;A\x1b\\"[..], &b"\x1b]133;A;cl=m\x07"[..]] {
            for k in 0..=mark.len() {
                let mut t = Tracker::default();
                t.feed_at(0, b"\x1b]7501;state=blocked:id=x\x07");
                let start = t.read_to;
                t.feed_at(start, &mark[..k]);
                let kept = serde_json::to_vec(&t.kept()).unwrap();
                let mut next = Tracker::from_kept(serde_json::from_slice(&kept).unwrap());
                next.feed_at(start + k as u64, &mark[k..]);
                assert!(next.records.is_empty(), "{:?} split at {k}: {:?}", String::from_utf8_lossy(mark), next.records);
            }
        }
        // partway into someone else's OSC isn't kept: it's skipped either way
        let mut t = Tracker::default();
        t.feed(b"\x1b]52;c;aGVsbG8=");
        assert!(!t.midway());
        t.feed(b"\x1b]75");
        assert!(t.midway());
    }

    /// Output a keeper replays to the next node (what the last one never acked) is read only past where the last
    /// one had got to, so a query isn't answered twice nor a report applied twice (osc-review, thread 7940 [9347]).
    #[test]
    fn output_is_read_once_across_nodes() {
        let mut t = Tracker::default();
        let asked = b"before\x1b]7501;?\x07\x1b]7501;state=blocked:id=x\x07";
        let fed = t.feed_at(0, asked);
        assert_eq!((fed.replies.len(), fed.changed), (1, true));
        let kept = serde_json::to_vec(&t.kept()).unwrap();
        // the next node: the same bytes again, then more after them in one chunk
        let mut next = Tracker::from_kept(serde_json::from_slice(&kept).unwrap());
        assert_eq!(next.records.len(), 1);
        assert_eq!(next.feed_at(0, asked), Fed::default());
        let mut more = asked.to_vec();
        more.extend_from_slice(b"\x1b]7501;?\x1b\\");
        let fed = next.feed_at(0, &more);
        assert_eq!(fed.replies, vec![query_reply(false)], "only the new query is answered");
        assert_eq!(next.read_to, more.len() as u64);
    }

    #[test]
    fn text_is_checked_whole() {
        // padding optional
        assert_eq!(report("state=idle:msg=aGk").msg.as_deref(), Some("hi"));
        assert_eq!(report("state=idle:msg=aGk=").msg.as_deref(), Some("hi"));
        // control characters, newline and tab included, discard the report
        for bad in ["a\nb", "a\tb", "a\u{1b}[31mb", "a\u{85}b", "a\u{7f}"] {
            assert_eq!(ignored(&format!("state=done:msg={}", b64(bad))), "a control character in text", "{bad:?}");
            assert_eq!(ignored(&format!("state=done:title={}", b64(bad))), "a control character in text");
        }
        assert_eq!(ignored("state=done:msg=A"), "bad base64");
        // a byte outside the value set: the pair is malformed and skipped
        assert_eq!(report("state=done:msg=@@@@").msg, None);
        assert_eq!(ignored(&format!("state=done:msg={}", STANDARD.encode([0xff, 0xfe]))), "text isn't UTF-8");
        // limits: decoded and encoded
        assert!(matches!(
            parse_body(format!("state=done:msg={}", b64(&"x".repeat(2048))).as_bytes()),
            Parsed::Report(_)
        ));
        assert_eq!(ignored(&format!("state=done:msg={}", b64(&"x".repeat(2049)))), "text over its limit");
        assert_eq!(ignored(&format!("state=done:title={}", b64(&"x".repeat(193)))), "text over its encoded limit");
        assert_eq!(ignored(&format!("state=done:msg={}", "A".repeat(2733))), "text over its encoded limit");
        // non-ASCII text is fine, and nothing is markup
        assert_eq!(
            report(&format!("state=done:msg={}", b64("<b>déployé ✓</b>"))).msg.as_deref(),
            Some("<b>déployé ✓</b>")
        );
        // a discarded report touches no record
        let mut t = Tracker::default();
        t.feed(b"\x1b]7501;state=blocked:kind=question\x07");
        let fed = t.feed(format!("\x1b]7501;state=idle:msg={}\x07", b64("a\nb")).as_bytes());
        assert!(!fed.changed && fed.ignored == vec!["a control character in text"]);
        assert_eq!(t.records.get("").unwrap().state, State::Blocked);
    }

    #[test]
    fn the_scanner_finds_sequences_across_reads_and_skips_the_rest() {
        let mut t = Tracker::default();
        let whole =
            format!("hello\x1b[1mbold\x1b]0;title\x07\x1b]7501;state=working:msg={}\x1b\\done", b64("Building"));
        // one byte at a time
        for b in whole.as_bytes() {
            t.feed(std::slice::from_ref(b));
        }
        assert_eq!(t.records.get("").unwrap().msg.as_deref(), Some("Building"));
        // other OSCs aren't kept, whatever their size (an OSC 52 of a megabyte)
        let mut s = Scanner::default();
        let mut big = b"\x1b]52;c;".to_vec();
        big.extend(std::iter::repeat_n(b'A', 1 << 20));
        assert!(s.feed(&big).is_empty());
        assert!(s.buf.capacity() < 64, "nothing of the OSC 52 was kept");
        let found = s.feed(b"\x07\x1b]7501;state=idle\x07");
        assert_eq!(found, vec![Found::Status { body: b"state=idle".to_vec(), bel: true }]);
        // an ESC that isn't ST ends the OSC unfinished; what follows is read afresh
        let found = s.feed(b"\x1b]7501;state=blocked\x1b[0m\x1b]7501;state=idle\x1b\\");
        assert_eq!(found, vec![Found::Status { body: b"state=idle".to_vec(), bel: false }]);
        // CAN cancels
        assert!(s.feed(b"\x1b]7501;state=idle\x18\x07").is_empty());
        // 7501 only as the whole number
        assert!(s.feed(b"\x1b]75012;state=idle\x07\x1b]750;state=idle\x07").is_empty());
        // RIS and a prompt
        assert_eq!(
            s.feed(b"\x1bc\x1b]133;A\x1b\\\x1b]133;A;cl=m\x07\x1b]133;B\x07"),
            vec![Found::Reset, Found::Prompt, Found::Prompt]
        );
    }

    #[test]
    fn the_whole_sequence_is_at_most_4096_bytes() {
        // ESC ] (2) + "7501;" (5) + body + ESC \ (2) = 4096 at most
        let fits = format!("state=idle:x={}", "a".repeat(4096 - 2 - 5 - 2 - "state=idle:x=".len()));
        let mut s = Scanner::default();
        let found = s.feed(format!("\x1b]7501;{fits}\x1b\\").as_bytes());
        assert_eq!(found.len(), 1);
        let over = format!("{fits}a");
        assert!(s.feed(format!("\x1b]7501;{over}\x1b\\").as_bytes()).is_empty());
        // with BEL, one byte more fits
        assert_eq!(s.feed(format!("\x1b]7501;{over}\x07").as_bytes()).len(), 1);
        // and the scanner carries on after one that was too long
        assert_eq!(s.feed(b"\x1b]7501;state=done\x07").len(), 1);
    }

    #[test]
    fn feature_detection_is_answered_with_nothing_from_any_report() {
        let mut t = Tracker::default();
        t.feed(format!("\x1b]7501;state=blocked:msg={}\x07", b64("secret")).as_bytes());
        let fed = t.feed(b"\x1b]7501;?\x1b\\");
        assert_eq!(fed.replies, vec![b"\x1b]7501;?\x1b\\".to_vec()]);
        let fed = t.feed(b"\x1b]7501;?\x07");
        assert_eq!(fed.replies, vec![b"\x1b]7501;?\x07".to_vec()]);
        assert!(!fed.changed);
    }

    #[test]
    fn prompts_exits_and_resets_drop_what_they_should() {
        let mut t = Tracker::default();
        for (id, state) in [("a", "working"), ("b", "blocked"), ("c", "done"), ("d", "error"), ("e", "idle")] {
            t.feed(format!("\x1b]7501;state={state}:id={id}\x07").as_bytes());
        }
        assert!(t.feed(b"\x1b]133;A\x07").changed);
        let mut left: Vec<&str> = t.records.map.keys().map(String::as_str).collect();
        left.sort();
        assert_eq!(left, vec!["c", "d", "e"], "working and blocked go; done, error (and idle) stay");
        t.feed(b"\x1b]7501;state=blocked:id=b\x07");
        assert!(t.exited());
        assert!(t.records.get("b").is_none());
        assert!(t.feed(b"\x1bc").changed);
        assert!(t.records.is_empty());
        // switching screens does nothing to them
        t.feed(b"\x1b]7501;state=done\x07\x1b[?1049h\x1b[?1049l");
        assert_eq!(t.records.len(), 1);
    }

    #[test]
    fn at_most_256_records_the_least_recent_going_first() {
        let mut r = Records::default();
        for i in 0..MAX_RECORDS {
            r.apply(report(&format!("state=working:id=r{i}")));
        }
        r.apply(report("state=done:id=r0")); // r0 is now the most recent
        r.apply(report("state=blocked:id=new"));
        assert_eq!(r.len(), MAX_RECORDS);
        assert!(r.get("r0").is_some() && r.get("r1").is_none() && r.get("new").is_some());
    }
}
