//! What keeping this machine awake comes to now (MB-781; docs/dev/keep-awake.md, "Modes"): one pure function of
//! node.toml's `[keep_awake]`, the power source, the work here and the time ([`decide`]). The keeper asks it at each
//! look; the tests ask it as a table.
//!
//! - **Modes:** `off` never holds; `always` holds while the node runs; `working` while an agent run, an extension
//!   job or a call goes here, and `linger` after the last ends, and for `linger` after a terminal's last input or
//!   output (a build printing away counts, a quiet prompt doesn't); `schedule` within its windows, in this machine's
//!   own time (a window that ends before it starts goes on past midnight).
//! - **A session wins over the mode:** `awake = true` holds until its `until` (or until it's removed), `false` lets
//!   the machine sleep until then. Once its `until` has passed it's over, and the keeper removes it from the file.
//! - **Battery:** on battery no mode holds unless `on_battery`; a session holds anyway (it's an ask, with an end).
//!   Either stops in Low Power Mode, and under `stop_below_percent`, but for a session started under that on
//!   purpose (the keeper first saw it there).
//! - **Display:** held too while the machine is, when `display` says so.

use std::time::Duration;

use crate::nodetoml::{self, KeepAwakeToml, Mode, Weekday};

/// Minutes in a week, a window's ring.
const WEEK: i64 = 7 * 1440;

/// `[keep_awake]`, with each key left out at its default (NodeSettings's descriptor).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    pub linger: Duration,
    pub windows: Vec<Window>,
    pub on_battery: bool,
    pub stop_below_percent: u32,
    pub display: bool,
    pub session: Option<Session>,
}

/// A window of the schedule: on these days, from one minute of the day to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub days: Vec<Weekday>,
    /// Minutes into the day: 08:00 is 480; `to` may be 1440 (24:00).
    pub from: u32,
    pub to: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub awake: bool,
    /// When it ends, in unix seconds; None: when it's removed.
    pub until: Option<i64>,
    pub by: Option<String>,
    pub why: Option<String>,
    /// Started on battery under `stop_below_percent` (the keeper saw it first there): it carries on under it.
    pub on_purpose: bool,
}

/// The power source.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Power {
    /// On battery (false: on power, or a machine with none).
    pub battery: bool,
    /// The battery's charge left, when there's one.
    pub percent: Option<u32>,
    pub low_power: bool,
}

/// The work going here.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Busy {
    pub runs: usize,
    pub jobs: usize,
    pub calls: usize,
    /// When each terminal open here last had input or output (unix seconds).
    pub terminals: Vec<i64>,
    /// When the last run, job or call ended (unix seconds): None while one goes on, or when none has since the node
    /// started.
    pub ended: Option<i64>,
}

impl Busy {
    /// A run, a job or a call goes on.
    pub fn going(&self) -> bool {
        self.runs + self.jobs + self.calls > 0
    }

    /// "2 agent runs, 1 terminal", or "" for none: `terminals` of them in use.
    fn words(&self, terminals: usize) -> String {
        let n = |count: usize, what: &str| {
            (count > 0).then(|| format!("{count} {what}{}", if count == 1 { "" } else { "s" }))
        };
        [n(self.runs, "agent run"), n(self.jobs, "extension job"), n(self.calls, "call"), n(terminals, "terminal")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Now, here: in unix seconds, and on this machine's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Now {
    pub unix: i64,
    /// This machine's offset from UTC now, in seconds east.
    pub offset: i64,
}

impl Now {
    /// This machine's, now.
    pub fn here() -> Now {
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Now { unix, offset: offset_at(unix) }
    }

    /// Minutes into the week (Monday 00:00 is 0), on this machine's clock.
    fn week_minute(&self) -> i64 {
        let local = self.unix + self.offset;
        let day = local.div_euclid(86400);
        // 1970-01-01 was a Thursday: three days after a Monday
        (day + 3).rem_euclid(7) * 1440 + local.rem_euclid(86400) / 60
    }

    /// A time as this machine's clock says it: `09:00` today, `Mon 09:00` on another day.
    pub fn clock(&self, at: i64) -> String {
        let (local, today) = (at + self.offset, (self.unix + self.offset).div_euclid(86400));
        let hm = format!("{:02}:{:02}", local.rem_euclid(86400) / 3600, local.rem_euclid(3600) / 60);
        let day = local.div_euclid(86400);
        if day == today {
            hm
        } else {
            const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
            format!("{} {hm}", DAYS[(day + 3).rem_euclid(7) as usize])
        }
    }
}

/// This machine's offset from UTC at unix time `t`, in seconds east.
#[cfg(unix)]
fn offset_at(t: i64) -> i64 {
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = t as libc::time_t;
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    tm.tm_gmtoff
}

#[cfg(not(unix))]
fn offset_at(_t: i64) -> i64 {
    0
}

/// What it comes to.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// Hold the machine awake.
    pub hold: bool,
    /// And the display.
    pub display: bool,
    /// The mode in effect: a session's (always, or off while it lets it sleep), else node.toml's.
    pub mode: Mode,
    /// Why it holds or doesn't, in a few words.
    pub why: String,
    /// What stops it holding when the mode says it should.
    pub blocked: Option<String>,
    /// When what it does now ends, if that's known (unix seconds).
    pub until: Option<i64>,
    /// The session's `until` has passed: the keeper removes it from node.toml.
    pub session_over: bool,
}

impl Settings {
    /// `[keep_awake]` as read, each key it leaves out at its default. node.toml's reader checked it, so a value
    /// that doesn't parse here is its default too.
    pub fn from_toml(t: &KeepAwakeToml) -> Settings {
        let default = |name: &str| nodetoml::key(name).map(|k| k.default.clone()).unwrap_or_default();
        let mode = t.mode.unwrap_or_else(|| {
            toml::Value::String(default("keep_awake.mode")).try_into().expect("KeepAwake.mode's default is a mode")
        });
        let linger = t.linger.clone().unwrap_or_else(|| default("keep_awake.linger"));
        let windows = t
            .windows
            .iter()
            .filter_map(|w| Some(Window { days: w.days.clone(), from: minute_of(&w.from)?, to: minute_of(&w.to)? }))
            .collect();
        let session = t.session.as_ref().map(|s| Session {
            awake: s.awake,
            until: s.until.as_ref().and_then(nodetoml::unix),
            by: s.by.clone(),
            why: s.why.clone(),
            on_purpose: false,
        });
        Settings {
            mode,
            linger: nodetoml::duration(&linger).unwrap_or_default(),
            windows,
            on_battery: t.on_battery.unwrap_or_else(|| default("keep_awake.on_battery") == "true"),
            stop_below_percent: t
                .stop_below_percent
                .unwrap_or_else(|| default("keep_awake.stop_below_percent").parse().unwrap_or_default()),
            display: t.display.unwrap_or_else(|| default("keep_awake.display") == "true"),
            session,
        }
    }

    /// The window `now` is in, by when it ends (minutes from now; windows that meet go on as one).
    fn inside(&self, now: i64) -> Option<i64> {
        let spans = self.spans();
        let covering = |at: i64| {
            spans
                .iter()
                .filter(|(start, len)| (at - start).rem_euclid(WEEK) < *len)
                .map(|(start, len)| len - (at - start).rem_euclid(WEEK))
                .max()
        };
        let mut ahead = covering(now)?;
        // a window that starts as another ends carries on
        for _ in 0..spans.len() {
            match covering(now + ahead) {
                Some(more) if ahead < WEEK => ahead += more,
                _ => break,
            }
        }
        Some(ahead.min(WEEK))
    }

    /// Minutes from now to the next window's start.
    fn next(&self, now: i64) -> Option<i64> {
        self.spans().iter().map(|(start, _)| (start - now).rem_euclid(WEEK)).filter(|m| *m > 0).min()
    }

    /// Each window on each of its days: (its start in minutes into the week, its length).
    fn spans(&self) -> Vec<(i64, i64)> {
        let mut out = vec![];
        for w in &self.windows {
            let len = if w.to > w.from { w.to - w.from } else { 1440 - w.from + w.to } as i64;
            for d in &w.days {
                out.push((day_index(*d) * 1440 + w.from as i64, len));
            }
        }
        out
    }
}

fn day_index(d: Weekday) -> i64 {
    match d {
        Weekday::Mon => 0,
        Weekday::Tue => 1,
        Weekday::Wed => 2,
        Weekday::Thu => 3,
        Weekday::Fri => 4,
        Weekday::Sat => 5,
        Weekday::Sun => 6,
    }
}

/// `08:00` as minutes into the day (480); `24:00` is 1440.
pub fn minute_of(hm: &str) -> Option<u32> {
    let (h, m) = hm.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h * 60 + m <= 1440 && m < 60).then_some(h * 60 + m)
}

/// A while, in words: `10 min`, `1 h 30 min`, `45 s`.
fn while_words(d: Duration) -> String {
    let s = d.as_secs();
    match (s / 3600, s % 3600 / 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (h, 0, 0) => format!("{h} h"),
        (h, m, _) if h > 0 => format!("{h} h {m} min"),
        (_, m, s) => format!("{m} min {s} s"),
    }
}

/// What it comes to: whether to hold the machine (and its display) awake, and why.
pub fn decide(s: &Settings, power: &Power, busy: &Busy, now: &Now) -> Decision {
    let session = s.session.as_ref().filter(|x| x.until.is_none_or(|u| u > now.unix));
    let session_over = s.session.is_some() && session.is_none();
    // the start of this minute, which a window's minutes count from
    let minute = now.unix - (now.unix + now.offset).rem_euclid(60);
    let (mode, want, why, until) = match session {
        Some(x) => {
            let whose = match (&x.by, &x.why) {
                (Some(b), Some(w)) => format!(" (@{b}: {w})"),
                (Some(b), None) => format!(" (@{b})"),
                (None, Some(w)) => format!(" ({w})"),
                (None, None) => String::new(),
            };
            let when = x.until.map_or("until it's turned off".to_string(), |u| format!("until {}", now.clock(u)));
            if x.awake {
                (Mode::Always, true, format!("{when}{whose}"), x.until)
            } else {
                (Mode::Off, false, format!("let it sleep {when}{whose}"), x.until)
            }
        }
        None => match s.mode {
            Mode::Off => (Mode::Off, false, "off".to_string(), None),
            Mode::Always => (Mode::Always, true, "always".to_string(), None),
            Mode::Working => {
                let linger = s.linger.as_secs() as i64;
                // a terminal counts for `linger` after its last input or output, and no longer
                let terminals: Vec<i64> =
                    busy.terminals.iter().map(|at| at + linger).filter(|end| *end > now.unix).collect();
                let after = busy.ended.map(|e| e + linger).filter(|end| *end > now.unix);
                if busy.going() || !terminals.is_empty() {
                    let until = if busy.going() { None } else { terminals.iter().max().copied().max(after) };
                    (Mode::Working, true, busy.words(terminals.len()), until)
                } else if let Some(end) = after {
                    let why = format!("{} after the last work here, until {}", while_words(s.linger), now.clock(end));
                    (Mode::Working, true, why, Some(end))
                } else {
                    (Mode::Working, false, "no work here".to_string(), None)
                }
            }
            Mode::Schedule => match s.inside(now.week_minute()) {
                Some(ahead) => {
                    let end = minute + ahead * 60;
                    (Mode::Schedule, true, format!("in its schedule until {}", now.clock(end)), Some(end))
                }
                None => {
                    let next = s.next(now.week_minute()).map(|m| minute + m * 60);
                    let why = match next {
                        Some(at) => format!("outside its schedule, which starts again {}", now.clock(at)),
                        None => "schedule mode, with no windows".to_string(),
                    };
                    (Mode::Schedule, false, why, next)
                }
            },
        },
    };
    // on battery a mode holds only with on_battery; a session is an ask with an end, and holds anyway
    let not_on_battery = session.is_none() && !s.on_battery;
    let below = power.percent.filter(|p| *p < s.stop_below_percent && !session.is_some_and(|x| x.on_purpose));
    let blocked = match (want && power.battery, not_on_battery, power.low_power, below) {
        (false, ..) => None,
        (true, true, ..) => Some("on battery".to_string()),
        (true, false, true, _) => Some("Low Power Mode".to_string()),
        (true, false, false, Some(p)) => Some(format!("battery at {p}%")),
        (true, false, false, None) => None,
    };
    let hold = want && blocked.is_none();
    Decision { hold, display: hold && s.display, mode, why, blocked, until, session_over }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sunday 1 Nov 2026, 04:00 UTC: the clock in UTC unless a case says.
    const T: i64 = 1_793_505_600;

    fn settings(mode: Mode) -> Settings {
        Settings { mode, ..Settings::from_toml(&KeepAwakeToml::default()) }
    }

    fn window(days: &[Weekday], from: &str, to: &str) -> Window {
        Window { days: days.to_vec(), from: minute_of(from).unwrap(), to: minute_of(to).unwrap() }
    }

    fn session(awake: bool, until: Option<i64>) -> Session {
        Session { awake, until, by: Some("james".into()), why: Some("rendering".into()), on_purpose: false }
    }

    const AC: Power = Power { battery: false, percent: None, low_power: false };
    const IDLE: Busy = Busy { runs: 0, jobs: 0, calls: 0, terminals: Vec::new(), ended: None };

    #[test]
    fn the_defaults_are_node_settings_s() {
        let s = Settings::from_toml(&KeepAwakeToml::default());
        assert_eq!(
            s,
            Settings {
                mode: Mode::Off,
                linger: Duration::from_secs(600),
                windows: vec![],
                on_battery: false,
                stop_below_percent: 20,
                display: false,
                session: None,
            }
        );
    }

    /// Each case: what's set, the power, the work and the time, and what it comes to.
    #[test]
    fn it_comes_to_what_the_prd_says() {
        use Weekday::*;
        let now = Now { unix: T, offset: 0 };
        let rome = Now { unix: T, offset: 3600 };
        let battery = |percent: u32| Power { battery: true, percent: Some(percent), low_power: false };
        let with = |f: &dyn Fn(&mut Settings)| {
            let mut s = settings(Mode::Off);
            f(&mut s);
            s
        };
        // hold, display, mode, why, blocked, until, session_over
        type Want<'a> = (bool, bool, Mode, &'a str, Option<&'a str>, Option<i64>, bool);
        let cases: Vec<(&str, Settings, Power, Busy, Now, Want)> = vec![
            ("off", settings(Mode::Off), AC, IDLE, now, (false, false, Mode::Off, "off", None, None, false)),
            (
                "off on battery isn't blocked",
                settings(Mode::Off),
                battery(10),
                IDLE,
                now,
                (false, false, Mode::Off, "off", None, None, false),
            ),
            ("always", settings(Mode::Always), AC, IDLE, now, (true, false, Mode::Always, "always", None, None, false)),
            (
                "always, with the display",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.display = true
                }),
                AC,
                IDLE,
                now,
                (true, true, Mode::Always, "always", None, None, false),
            ),
            (
                "working, busy",
                settings(Mode::Working),
                AC,
                Busy { runs: 2, terminals: vec![T - 5], ..IDLE },
                now,
                (true, false, Mode::Working, "2 agent runs, 1 terminal", None, None, false),
            ),
            (
                "working, a terminal printing away",
                settings(Mode::Working),
                AC,
                Busy { terminals: vec![T - 30, T - 7200], ..IDLE },
                now,
                (true, false, Mode::Working, "1 terminal", None, Some(T + 570), false),
            ),
            (
                "working, an idle open terminal",
                settings(Mode::Working),
                AC,
                Busy { terminals: vec![T - 3600], ..IDLE },
                now,
                (false, false, Mode::Working, "no work here", None, None, false),
            ),
            (
                "working, a terminal and a linger after a run",
                settings(Mode::Working),
                AC,
                Busy { terminals: vec![T - 400], ended: Some(T - 60), ..IDLE },
                now,
                (true, false, Mode::Working, "1 terminal", None, Some(T + 540), false),
            ),
            (
                "working, a job and a call",
                settings(Mode::Working),
                AC,
                Busy { jobs: 1, calls: 1, ..IDLE },
                now,
                (true, false, Mode::Working, "1 extension job, 1 call", None, None, false),
            ),
            (
                "working, lingering",
                settings(Mode::Working),
                AC,
                Busy { ended: Some(T - 300), ..IDLE },
                now,
                (
                    true,
                    false,
                    Mode::Working,
                    "10 min after the last work here, until 04:05",
                    None,
                    Some(T + 300),
                    false,
                ),
            ),
            (
                "working, linger over",
                settings(Mode::Working),
                AC,
                Busy { ended: Some(T - 660), ..IDLE },
                now,
                (false, false, Mode::Working, "no work here", None, None, false),
            ),
            (
                "working, nothing since it started",
                settings(Mode::Working),
                AC,
                IDLE,
                now,
                (false, false, Mode::Working, "no work here", None, None, false),
            ),
            (
                "working, a longer linger",
                with(&|s| {
                    s.mode = Mode::Working;
                    s.linger = Duration::from_secs(5400)
                }),
                AC,
                Busy { ended: Some(T - 600), ..IDLE },
                now,
                (
                    true,
                    false,
                    Mode::Working,
                    "1 h 30 min after the last work here, until 05:20",
                    None,
                    Some(T + 4800),
                    false,
                ),
            ),
            (
                "schedule, inside",
                with(&|s| {
                    s.mode = Mode::Schedule;
                    s.windows = vec![window(&[Sun], "03:00", "06:00")]
                }),
                AC,
                IDLE,
                now,
                (true, false, Mode::Schedule, "in its schedule until 06:00", None, Some(T + 7200), false),
            ),
            (
                "schedule, past midnight",
                with(&|s| {
                    s.mode = Mode::Schedule;
                    s.windows = vec![window(&[Sat], "22:00", "06:00")]
                }),
                AC,
                IDLE,
                now,
                (true, false, Mode::Schedule, "in its schedule until 06:00", None, Some(T + 7200), false),
            ),
            (
                "schedule, windows that meet",
                with(&|s| {
                    s.mode = Mode::Schedule;
                    s.windows = vec![window(&[Sat], "22:00", "05:00"), window(&[Sun], "05:00", "09:30")];
                }),
                AC,
                IDLE,
                now,
                (true, false, Mode::Schedule, "in its schedule until 09:30", None, Some(T + 19800), false),
            ),
            (
                "schedule, outside",
                with(&|s| {
                    s.mode = Mode::Schedule;
                    s.windows = vec![window(&[Mon, Fri], "08:00", "23:00")]
                }),
                AC,
                IDLE,
                now,
                (
                    false,
                    false,
                    Mode::Schedule,
                    "outside its schedule, which starts again Mon 08:00",
                    None,
                    Some(T + 28 * 3600),
                    false,
                ),
            ),
            (
                "schedule, in this machine's time",
                with(&|s| {
                    s.mode = Mode::Schedule;
                    s.windows = vec![window(&[Sun], "05:00", "06:00")]
                }),
                AC,
                IDLE,
                rome,
                (true, false, Mode::Schedule, "in its schedule until 06:00", None, Some(T + 3600), false),
            ),
            (
                "schedule, no windows",
                settings(Mode::Schedule),
                AC,
                IDLE,
                now,
                (false, false, Mode::Schedule, "schedule mode, with no windows", None, None, false),
            ),
            (
                "on battery",
                settings(Mode::Always),
                battery(80),
                IDLE,
                now,
                (false, false, Mode::Always, "always", Some("on battery"), None, false),
            ),
            (
                "on battery, allowed",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.on_battery = true
                }),
                battery(80),
                IDLE,
                now,
                (true, false, Mode::Always, "always", None, None, false),
            ),
            (
                "on battery, under the line",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.on_battery = true
                }),
                battery(18),
                IDLE,
                now,
                (false, false, Mode::Always, "always", Some("battery at 18%"), None, false),
            ),
            (
                "on battery, a line of its own",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.on_battery = true;
                    s.stop_below_percent = 50
                }),
                battery(40),
                IDLE,
                now,
                (false, false, Mode::Always, "always", Some("battery at 40%"), None, false),
            ),
            (
                "Low Power Mode",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.on_battery = true;
                    s.display = true
                }),
                Power { low_power: true, ..battery(90) },
                IDLE,
                now,
                (false, false, Mode::Always, "always", Some("Low Power Mode"), None, false),
            ),
            (
                "a session over the mode",
                with(&|s| s.session = Some(session(true, Some(T + 5 * 3600)))),
                AC,
                IDLE,
                now,
                (true, false, Mode::Always, "until 09:00 (@james: rendering)", None, Some(T + 5 * 3600), false),
            ),
            (
                "a session until it's turned off",
                with(&|s| s.session = Some(Session { by: None, why: None, ..session(true, None) })),
                AC,
                IDLE,
                now,
                (true, false, Mode::Always, "until it's turned off", None, None, false),
            ),
            (
                "a session into tomorrow",
                with(&|s| s.session = Some(Session { why: None, ..session(true, Some(T + 29 * 3600)) })),
                AC,
                IDLE,
                now,
                (true, false, Mode::Always, "until Mon 09:00 (@james)", None, Some(T + 29 * 3600), false),
            ),
            (
                "a session that lets it sleep",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.session = Some(session(false, Some(T + 3600)))
                }),
                AC,
                IDLE,
                now,
                (false, false, Mode::Off, "let it sleep until 05:00 (@james: rendering)", None, Some(T + 3600), false),
            ),
            (
                "a session over",
                with(&|s| {
                    s.mode = Mode::Always;
                    s.session = Some(session(false, Some(T)))
                }),
                AC,
                IDLE,
                now,
                (true, false, Mode::Always, "always", None, None, true),
            ),
            (
                "a session on battery, with on_battery off",
                with(&|s| s.session = Some(session(true, None))),
                battery(60),
                IDLE,
                now,
                (true, false, Mode::Always, "until it's turned off (@james: rendering)", None, None, false),
            ),
            (
                "a session on battery in Low Power Mode",
                with(&|s| s.session = Some(session(true, None))),
                Power { low_power: true, ..battery(60) },
                IDLE,
                now,
                (
                    false,
                    false,
                    Mode::Always,
                    "until it's turned off (@james: rendering)",
                    Some("Low Power Mode"),
                    None,
                    false,
                ),
            ),
            (
                "a session under the line",
                with(&|s| s.session = Some(session(true, None))),
                battery(15),
                IDLE,
                now,
                (
                    false,
                    false,
                    Mode::Always,
                    "until it's turned off (@james: rendering)",
                    Some("battery at 15%"),
                    None,
                    false,
                ),
            ),
            (
                "a session started under the line",
                with(&|s| s.session = Some(Session { on_purpose: true, ..session(true, None) })),
                battery(15),
                IDLE,
                now,
                (true, false, Mode::Always, "until it's turned off (@james: rendering)", None, None, false),
            ),
            (
                "a session started under the line, in Low Power Mode",
                with(&|s| {
                    s.on_battery = true;
                    s.session = Some(Session { on_purpose: true, ..session(true, None) });
                }),
                Power { low_power: true, ..battery(15) },
                IDLE,
                now,
                (
                    false,
                    false,
                    Mode::Always,
                    "until it's turned off (@james: rendering)",
                    Some("Low Power Mode"),
                    None,
                    false,
                ),
            ),
        ];
        let mut wrong = vec![];
        for (name, s, power, busy, now, want) in &cases {
            let d = decide(s, power, busy, now);
            let got = (d.hold, d.display, d.mode, d.why.as_str(), d.blocked.as_deref(), d.until, d.session_over);
            if got != *want {
                wrong.push(format!("{name}:\n  got  {got:?}\n  want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{} of {} cases:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
    }

    #[test]
    fn a_clock_says_the_day_when_it_isn_t_today() {
        let now = Now { unix: T, offset: 0 };
        assert_eq!(now.clock(T + 3600), "05:00");
        assert_eq!(now.clock(T + 20 * 3600), "Mon 00:00");
        assert_eq!(now.clock(T - 5 * 3600), "Sat 23:00");
        assert_eq!(Now { unix: T, offset: -5 * 3600 }.clock(T), "23:00", "Saturday evening in New York");
        assert_eq!(Now { unix: T, offset: 0 }.week_minute(), 6 * 1440 + 240, "Sunday 04:00");
    }

    #[test]
    fn a_time_of_day_is_minutes() {
        assert_eq!((minute_of("08:00"), minute_of("23:59"), minute_of("24:00")), (Some(480), Some(1439), Some(1440)));
        assert_eq!((minute_of("24:01"), minute_of("8"), minute_of("08:60")), (None, None, None));
    }
}
