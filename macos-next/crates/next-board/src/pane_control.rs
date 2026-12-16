//! Controlling a screen pane's Mac from here (EXT-60; Swift's Panes/PaneControl.swift, docs/dev/panes.md "Remote
//! control"). On, the app signs `{op: "pane.control", ws, machine, extension, pane, until, ts, nonce}` with this
//! device's key and sends it with `ControlPane`; off sends `ControlPane` with no grant. Core can't make one. The node
//! checks it, tells the extension, and says `paneCtl controlled {until, by, reason}`: that's what the switch shows.
//! While it holds, the pointer, scrolls, keys and pastes over the picture go to the node as the pane's inputs
//! (`pointer`, `scroll`, `key`, `text`), x and y 0–1 of the picture shown, moves and scrolls at most 30 a second.
//!
//! The screen extension types a key by its macOS key code alone (pointman-screen's src/control.rs): `chars` goes
//! too, as Swift sends it, but nothing reads it. A paste goes as `text`, typed as it is.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

/// A grant lasts an hour at most (`until` ≤ `ts` + 3600).
pub const HOUR: i64 = 3600;
/// How long the switch waits for the node to say it holds the grant.
pub const ANSWER_WITHIN: i64 = 15;
/// What the switch says when the node never answered.
pub const NO_ANSWER: &str = "The Mac didn't answer. Try again.";

/// A video pane can be controlled from here when its `opened` says so (`control`, EXT-156; iOS's `controllable`), and
/// the screen extension's always.
pub fn controllable(ext: &str, video: bool, control: bool) -> bool {
    video && (control || ext == "screen")
}

/// A pointer's phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Move,
    Down,
    Up,
}

/// A pointer's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

/// One input to the controlled Mac, as the pane's input event (Swift's `RemoteEvent`).
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEvent {
    /// x and y from 0 to 1 of the picture; `clicks` counts a double click as 2; `mods` held with it
    Pointer { x: f64, y: f64, phase: Phase, button: Button, clicks: u32, mods: Vec<&'static str> },
    /// in pixels, signed as AppKit's scrolling deltas (dy > 0 scrolls up), at x and y of the picture
    Scroll { dx: f64, dy: f64, x: f64, y: f64 },
    /// a macOS virtual key code, the characters it types, the modifiers held, down or up
    Key { code: u16, chars: String, mods: Vec<&'static str>, down: bool },
    /// a paste: typed as it is
    Text(String),
}

/// 4 places for a position (a 1/10000 of the picture), 1 for a scroll's pixels, as Swift's `wire`: the nearest number
/// to those digits, which JSON then writes as just them (0.9877, never 0.98770000000000002).
pub fn wire(v: f64, places: usize) -> Value {
    let v = if v.is_finite() { v } else { 0.0 };
    let n: f64 = format!("{v:.places$}").parse().unwrap_or(0.0);
    // -0.0 is written "-0.0": as Swift's, a plain 0
    json!(if n == 0.0 { 0.0 } else { n })
}

impl RemoteEvent {
    /// its kind as the wire has it
    pub fn kind(&self) -> &'static str {
        match self {
            RemoteEvent::Pointer { .. } => "pointer",
            RemoteEvent::Scroll { .. } => "scroll",
            RemoteEvent::Key { .. } => "key",
            RemoteEvent::Text(_) => "text",
        }
    }

    /// The rest of it, as the frame's `fields` (Swift's `event` without its `kind`).
    pub fn fields(&self) -> Map<String, Value> {
        let mut e = Map::new();
        match self {
            RemoteEvent::Pointer { x, y, phase, button, clicks, mods } => {
                e.insert("x".into(), wire(*x, 4));
                e.insert("y".into(), wire(*y, 4));
                let phase = match phase {
                    Phase::Move => "move",
                    Phase::Down => "down",
                    Phase::Up => "up",
                };
                e.insert("phase".into(), phase.into());
                if phase != "move" {
                    e.insert("button".into(), (if *button == Button::Right { "right" } else { "left" }).into());
                    e.insert("clicks".into(), (*clicks).max(1).into());
                }
                if !mods.is_empty() {
                    e.insert("mods".into(), json!(mods));
                }
            }
            RemoteEvent::Scroll { dx, dy, x, y } => {
                e.insert("dx".into(), wire(*dx, 1));
                e.insert("dy".into(), wire(*dy, 1));
                e.insert("x".into(), wire(*x, 4));
                e.insert("y".into(), wire(*y, 4));
            }
            RemoteEvent::Key { code, chars, mods, down } => {
                e.insert("code".into(), (*code).into());
                e.insert("chars".into(), chars.clone().into());
                e.insert("mods".into(), json!(mods));
                e.insert("phase".into(), (if *down { "down" } else { "up" }).into());
            }
            RemoteEvent::Text(text) => {
                e.insert("text".into(), text.clone().into());
            }
        }
        e
    }

    /// As the stream's `pane` frame carries it (stream.proto's PaneInput).
    pub fn typed(&self) -> Value {
        json!({"kind": self.kind(), "fields": self.fields()})
    }

    /// As the node passes it to the extension: Swift's `event`, its kind and its fields.
    pub fn event(&self) -> Value {
        let mut e = self.fields();
        e.insert("kind".into(), self.kind().into());
        Value::Object(e)
    }

    pub fn is_move(&self) -> bool {
        matches!(self, RemoteEvent::Pointer { phase: Phase::Move, .. })
    }
}

/// The modifiers as the events name them, in the design's order: cmd, opt, ctrl, shift.
pub fn mods(cmd: bool, opt: bool, ctrl: bool, shift: bool) -> Vec<&'static str> {
    [(cmd, "cmd"), (opt, "opt"), (ctrl, "ctrl"), (shift, "shift")]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, n)| n)
        .collect()
}

/// The grant the node holds now: until when (unix seconds), and who has it, from which device, as the node says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub until: i64,
    pub person: Option<String>,
    pub device: Option<String>,
}

/// A screen pane's control from here (Swift's `PaneControl`): what the node last said of the grant, and whether one's
/// been asked for. Times are unix seconds, so a grant past its `until` is off without anyone saying so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneControl {
    grant: Option<Grant>,
    /// turned on at this time, waiting for the node to say so
    asked_at: Option<i64>,
    /// why it couldn't start, or ended: core's refusal, or the extension's note (Accessibility)
    problem: Option<String>,
}

impl PaneControl {
    /// the keys and pointer go to the Mac
    pub fn on(&self, now: i64) -> bool {
        self.grant(now).is_some()
    }

    /// the grant, while it holds
    pub fn grant(&self, now: i64) -> Option<&Grant> {
        self.grant.as_ref().filter(|g| g.until > now)
    }

    /// asked for, and the node hasn't answered yet (nor did the wait run out)
    pub fn asking(&self, now: i64) -> bool {
        self.asked_at.is_some_and(|t| now < t + ANSWER_WITHIN)
    }

    /// why it's off: what core or the node said, or that the node never answered
    pub fn problem(&self, now: i64) -> Option<String> {
        if self.asked_at.is_some() && !self.asking(now) {
            return Some(NO_ANSWER.into());
        }
        self.problem.clone()
    }

    /// Turned on: on, unless the node says otherwise (or nothing within `ANSWER_WITHIN`).
    pub fn asked(&mut self, now: i64) {
        self.asked_at = Some(now);
        self.problem = None;
    }

    /// Core said no (it isn't the pane's person, the device has no key…): the switch goes back off.
    pub fn refused(&mut self, why: &str) {
        self.asked_at = None;
        self.grant = None;
        self.problem = Some(why.to_string());
    }

    /// Given back here: off at once, before core hears it, so nothing more goes.
    pub fn gave_back(&mut self) {
        *self = PaneControl::default();
    }

    /// `paneCtl controlled {until, by: {person, device}, reason}`: what the node holds now. No `until`, or one that's
    /// past: none, and why, if it said.
    pub fn controlled(
        &mut self,
        until: Option<i64>,
        person: Option<String>,
        device: Option<String>,
        reason: Option<String>,
        now: i64,
    ) {
        self.asked_at = None;
        match until.filter(|u| *u > now) {
            Some(until) => {
                self.grant = Some(Grant { until, person, device });
                self.problem = None;
            }
            None => {
                self.grant = None;
                self.problem = reason.filter(|r| !r.trim().is_empty());
            }
        }
    }

    /// the pane closed
    pub fn stop(&mut self) {
        self.asked_at = None;
        self.grant = None;
    }
}

/// `paneCtl.controlled` as the stream's JSON has it: `until` (an RFC 3339 time), `by.person.name`, `by.device.name`,
/// `reason`. The until as unix seconds, then who, from which device, and why.
pub fn controlled_of(c: &Value) -> (Option<i64>, Option<String>, Option<String>, Option<String>) {
    let word = |v: Option<&Value>| v.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let until = c.get("until").and_then(Value::as_str).and_then(unix_of);
    (until, word(c.pointer("/by/person/name")), word(c.pointer("/by/device/name")), word(c.get("reason")))
}

/// An RFC 3339 time in UTC (`2026-11-14T03:00:00Z`, fractions and an offset taken too) as unix seconds.
pub fn unix_of(t: &str) -> Option<i64> {
    let t = t.trim();
    let (date, rest) = t.split_once(['T', 't', ' '])?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (clock, offset) = match rest.find(['Z', 'z', '+', '-']) {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    let mut c = clock.splitn(3, ':');
    let (hh, mm) = (c.next()?.parse::<i64>().ok()?, c.next()?.parse::<i64>().ok()?);
    let ss = c.next().map(|s| s.split('.').next().unwrap_or("0").parse::<i64>().ok()).unwrap_or(Some(0))?;
    let off = match offset.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let (oh, om) = offset[1..].split_once(':').unwrap_or((&offset[1..], "0"));
            let secs = oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60;
            if sign == '+' { secs } else { -secs }
        }
        _ => 0,
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // days from the civil date (Howard Hinnant's), as controlled::rfc3339 goes the other way
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - off)
}

/// Moves and scrolls at most 30 a second (Swift's `RemotePacer`): one that comes sooner waits for its turn, and a
/// newer one takes its place (scrolls add up), so the last always goes. Anything else (a click, a key) goes at once,
/// after what's waiting, so it lands where the pointer was. Times in seconds, from any clock that only goes forward.
#[derive(Clone, Debug, Default)]
pub struct Pacer {
    last: Option<f64>,
    waiting_move: Option<RemoteEvent>,
    waiting_scroll: Option<(f64, f64, f64, f64)>,
}

impl Pacer {
    pub const GAP: f64 = 1.0 / 30.0;

    /// What goes now of `event` and what was waiting, in order.
    pub fn take(&mut self, event: RemoteEvent, now: f64) -> Vec<RemoteEvent> {
        match event {
            RemoteEvent::Pointer { phase: Phase::Move, .. } => {
                self.waiting_move = Some(event);
                self.pace(now)
            }
            RemoteEvent::Scroll { dx, dy, x, y } => {
                let (wx, wy) = self.waiting_scroll.map(|(a, b, _, _)| (a, b)).unwrap_or((0.0, 0.0));
                self.waiting_scroll = Some((dx + wx, dy + wy, x, y));
                self.pace(now)
            }
            other => {
                let mut out = self.flush(now);
                out.push(other);
                out
            }
        }
    }

    /// What's waiting, now.
    pub fn flush(&mut self, now: f64) -> Vec<RemoteEvent> {
        let mut out = vec![];
        if let Some(m) = self.waiting_move.take() {
            out.push(m);
        }
        if let Some((dx, dy, x, y)) = self.waiting_scroll.take() {
            out.push(RemoteEvent::Scroll { dx, dy, x, y });
        }
        self.last = Some(now);
        out
    }

    /// What's waiting once its turn has come (the view's timer looks); nothing before.
    pub fn due(&mut self, now: f64) -> Vec<RemoteEvent> {
        if !self.waits() || self.last.is_some_and(|l| now < l + Self::GAP) {
            return vec![];
        }
        self.flush(now)
    }

    /// something waits for its turn
    pub fn waits(&self) -> bool {
        self.waiting_move.is_some() || self.waiting_scroll.is_some()
    }

    /// What's waiting is dropped (control given back).
    pub fn drop_waiting(&mut self) {
        self.waiting_move = None;
        self.waiting_scroll = None;
    }

    fn pace(&mut self, now: f64) -> Vec<RemoteEvent> {
        if self.last.is_none_or(|l| now >= l + Self::GAP) { self.flush(now) } else { vec![] }
    }
}

/// Esc twice within half a second gives the keys back (the first still goes to the Mac).
#[derive(Clone, Copy, Debug, Default)]
pub struct EscapeTwice {
    last: Option<f64>,
}

impl EscapeTwice {
    pub const WITHIN: f64 = 0.5;

    /// true on the second
    pub fn press(&mut self, t: f64) -> bool {
        if self.last.is_some_and(|l| t - l <= Self::WITHIN) {
            self.last = None;
            return true;
        }
        self.last = Some(t);
        false
    }

    /// another key between them
    pub fn other(&mut self) {
        self.last = None;
    }
}

/// The fixture's screen pane and its control (`POINTMAN_NEXT_SCREEN_PANE=1`, or a test's `shown`): a screen pane of
/// mac-m4's, listed after the fixture's own so no other pane moves; Control grants at once, for an hour, unless
/// `refuse` says why not; what's sent is kept.
#[derive(Clone, Debug, Default)]
pub struct FixtureScreen {
    pub shown: bool,
    pub controls: HashMap<String, PaneControl>,
    /// each input sent to a controlled Mac, in order: (the pane, the input)
    pub sent: Vec<(String, RemoteEvent)>,
    /// set: Control is refused with this
    pub refuse: Option<String>,
    /// set: the node never answers, so Control waits, then says so
    pub silent: bool,
}

/// the fixture's screen pane's id
pub const FIXTURE_SCREEN: &str = "pane_8";

impl FixtureScreen {
    pub fn from_env() -> FixtureScreen {
        let on = std::env::var("POINTMAN_NEXT_SCREEN_PANE")
            .is_ok_and(|v| ["1", "on", "true", "yes"].contains(&v.trim().to_ascii_lowercase().as_str()));
        FixtureScreen { shown: on, ..Default::default() }
    }

    /// The pane as core lists it.
    pub fn pane() -> Value {
        json!({"id": FIXTURE_SCREEN, "extension": {"id": "screen"}, "open": "live", "title": "mac-m4", "state": "STATE_OPEN",
               "format": "PANE_FORMAT_VIDEO", "machine": {"id": "machine_1", "name": "mac-m4"}})
    }

    pub fn control(&self, pane: &str) -> PaneControl {
        self.controls.get(pane).cloned().unwrap_or_default()
    }

    pub fn set(&mut self, pane: &str, on: bool, now: i64) -> Result<(), String> {
        if pane != FIXTURE_SCREEN || !self.shown {
            return Err("That pane's Mac can't be controlled from here.".into());
        }
        let c = self.controls.entry(pane.to_string()).or_default();
        if !on {
            c.gave_back();
            return Ok(());
        }
        c.asked(now);
        if let Some(why) = &self.refuse {
            c.refused(why);
        } else if !self.silent {
            c.controlled(Some(now + HOUR), Some("james".into()), Some("This Mac".into()), None, now);
        }
        Ok(())
    }

    pub fn send(&mut self, pane: &str, event: RemoteEvent, now: i64) -> Result<(), String> {
        if !self.control(pane).on(now) {
            return Err("control is off".into());
        }
        self.sent.push((pane.to_string(), event));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind goes as Swift's `RemoteEvent.event` makes it: positions to 4 places, scrolls to 1, a press's button
    /// and clicks (at least 1), mods only when held; a key's code, chars, mods (always) and phase.
    #[test]
    fn each_input_goes_as_swift_sends_it() {
        let down = RemoteEvent::Pointer {
            x: 0.987_654,
            y: 0.25,
            phase: Phase::Down,
            button: Button::Left,
            clicks: 0,
            mods: mods(true, false, false, true),
        };
        assert_eq!(
            down.event(),
            json!({"kind": "pointer", "x": 0.9877, "y": 0.25, "phase": "down", "button": "left", "clicks": 1, "mods": ["cmd", "shift"]})
        );
        let mv =
            RemoteEvent::Pointer { x: 0.5, y: 0.1, phase: Phase::Move, button: Button::Right, clicks: 2, mods: vec![] };
        assert_eq!(
            mv.event(),
            json!({"kind": "pointer", "x": 0.5, "y": 0.1, "phase": "move"}),
            "a move names no button"
        );
        let scroll = RemoteEvent::Scroll { dx: -0.04, dy: 12.345, x: 0.5, y: 0.5 };
        assert_eq!(scroll.event(), json!({"kind": "scroll", "dx": 0.0, "dy": 12.3, "x": 0.5, "y": 0.5}));
        let key = RemoteEvent::Key { code: 8, chars: "c".into(), mods: mods(true, false, false, false), down: true };
        assert_eq!(key.event(), json!({"kind": "key", "code": 8, "chars": "c", "mods": ["cmd"], "phase": "down"}));
        assert_eq!(
            RemoteEvent::Text("hi\nthere".into()).typed(),
            json!({"kind": "text", "fields": {"text": "hi\nthere"}})
        );
        assert_eq!(serde_json::to_string(&wire(0.987_654_321, 4)).unwrap(), "0.9877");
        assert_eq!(wire(f64::NAN, 4), json!(0.0));
    }

    /// On waits for the node; its `controlled` turns it on until its time; a past or missing until is off, with its
    /// reason; no answer in 15 s says so; given back is off at once.
    #[test]
    fn control_is_what_the_node_says_and_runs_out_on_its_own() {
        let mut c = PaneControl::default();
        c.asked(100);
        assert!(c.asking(100) && !c.on(100) && c.problem(100).is_none());
        c.controlled(Some(100 + HOUR), Some("james".into()), Some("James's iPad".into()), None, 101);
        assert!(c.on(101) && !c.asking(101));
        assert_eq!(c.grant(101).and_then(|g| g.person.clone()).as_deref(), Some("james"));
        assert!(!c.on(100 + HOUR), "ends at its until without anyone saying so");

        c.controlled(None, None, None, Some("Allow Pointman in Accessibility".into()), 200);
        assert!(!c.on(200));
        assert_eq!(c.problem(200).as_deref(), Some("Allow Pointman in Accessibility"));

        c.asked(300);
        assert!(c.asking(314));
        assert!(!c.asking(315));
        assert_eq!(c.problem(315).as_deref(), Some(NO_ANSWER));

        c.controlled(Some(1_000), None, None, None, 400);
        c.gave_back();
        assert_eq!(c, PaneControl::default());

        c.asked(500);
        c.refused("This device has no key of its own.");
        assert!(!c.asking(500) && !c.on(500));
        assert_eq!(c.problem(500).as_deref(), Some("This device has no key of its own."));
    }

    #[test]
    fn controlled_reads_the_streams_json() {
        let c = json!({"until": "2026-11-14T03:00:00Z", "by": {"person": {"name": "james"}, "device": {"name": "James's iPad"}}});
        assert_eq!(controlled_of(&c), (Some(1_794_625_200), Some("james".into()), Some("James's iPad".into()), None));
        assert_eq!(controlled_of(&json!({"reason": "turned off"})), (None, None, None, Some("turned off".into())));
        assert_eq!(unix_of("2026-11-14T11:00:00.250+08:00"), Some(1_794_625_200));
        assert_eq!(unix_of(&crate::controlled::rfc3339(1_794_625_200)), Some(1_794_625_200), "both ways agree");
        assert_eq!(unix_of("not a time"), None);
    }

    /// Moves go at most 30 a second and the newest wins; scrolls add up; a click goes at once, after what waited.
    #[test]
    fn moves_and_scrolls_are_paced_and_a_click_goes_after_them() {
        let at = |x: f64| RemoteEvent::Pointer {
            x,
            y: 0.5,
            phase: Phase::Move,
            button: Button::Left,
            clicks: 0,
            mods: vec![],
        };
        let mut p = Pacer::default();
        assert_eq!(p.take(at(0.1), 0.0), vec![at(0.1)], "the first goes at once");
        assert!(p.take(at(0.2), 0.01).is_empty());
        assert!(p.take(at(0.3), 0.02).is_empty(), "waits for its turn");
        assert!(p.due(0.03).is_empty());
        assert_eq!(p.due(0.034), vec![at(0.3)], "the newest, on its turn");
        assert!(p.take(RemoteEvent::Scroll { dx: 0.0, dy: 2.0, x: 0.5, y: 0.5 }, 0.04).is_empty());
        assert!(p.take(RemoteEvent::Scroll { dx: 1.0, dy: 3.0, x: 0.6, y: 0.5 }, 0.05).is_empty());
        let click =
            RemoteEvent::Pointer { x: 0.6, y: 0.5, phase: Phase::Down, button: Button::Left, clicks: 1, mods: vec![] };
        assert_eq!(p.take(click.clone(), 0.06), vec![RemoteEvent::Scroll { dx: 1.0, dy: 5.0, x: 0.6, y: 0.5 }, click]);
        p.take(at(0.9), 0.07);
        p.drop_waiting();
        assert!(!p.waits() && p.due(1.0).is_empty(), "given back: what waited is dropped");
    }

    #[test]
    fn escape_twice_within_half_a_second_and_nothing_between() {
        let mut e = EscapeTwice::default();
        assert!(!e.press(1.0));
        assert!(e.press(1.4));
        assert!(!e.press(2.0));
        e.other();
        assert!(!e.press(2.2), "a key between starts again");
        assert!(!e.press(2.8), "too slow");
    }

    #[test]
    fn a_video_pane_can_be_controlled_when_it_says_so_or_is_the_screens() {
        assert!(controllable("screen", true, false));
        assert!(controllable("browser", true, true), "the browser's sign-in pane says control (EXT-219)");
        assert!(!controllable("screen", false, true));
        assert!(!controllable("cam", true, false), "no flag and not the screen's: no switch");
    }

    #[test]
    fn the_fixtures_screen_grants_at_once_and_keeps_what_was_sent_only_while_on() {
        let mut s = FixtureScreen { shown: true, ..Default::default() };
        let key = RemoteEvent::Key { code: 0, chars: "a".into(), mods: vec![], down: true };
        assert_eq!(s.send(FIXTURE_SCREEN, key.clone(), 10), Err("control is off".into()));
        s.set(FIXTURE_SCREEN, true, 10).unwrap();
        assert!(s.control(FIXTURE_SCREEN).on(11));
        s.send(FIXTURE_SCREEN, key.clone(), 11).unwrap();
        assert_eq!(s.sent, vec![(FIXTURE_SCREEN.to_string(), key)]);
        s.set(FIXTURE_SCREEN, false, 12).unwrap();
        assert!(!s.control(FIXTURE_SCREEN).on(12));
        s.refuse = Some("Not that Mac.".into());
        s.set(FIXTURE_SCREEN, true, 13).unwrap();
        assert_eq!(s.control(FIXTURE_SCREEN).problem(13).as_deref(), Some("Not that Mac."));
        assert!(s.set("pane_4", true, 13).is_err(), "a pane that isn't the screen's");
    }
}
