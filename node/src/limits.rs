//! An agent whose account is out of usage (thread 11406: sr-nixos was silent for 3.5 h while every run nixos's
//! node started for it failed at once on Claude Code's `You've hit your org's monthly spend limit · … · your
//! weekly limit resets Oct 17, 8am (Europe/Rome)`, and only the node's log said so). A run (runs.rs) or a
//! resident session's turn (wakes.rs, from its StopFailure hook) that stopped at its account's usage or spend
//! limit ends failed with `limit` (`{harness, resets_at, message}`) on `PATCH /v1/node/runs/{id}`, so core says
//! in the thread that the agent is out of usage until then (unheard.py).
//!
//! - **A limit:** Claude Code's last `rate_limit_event` said `rejected`, or the harness's words say a usage or
//!   spend limit was hit: Claude Code's `You've hit your session limit` (weekly, monthly spend, org's …) and its
//!   older `Claude AI usage limit reached|<unix time>`, Codex's `You've hit your usage limit`. A server's rate
//!   limit (a 429 that passes) isn't.
//! - **When it resets,** in unix seconds: the rejected event's `resetsAt`, else the words. Claude Code's
//!   `resets 1:40am`, `resets Oct 15 at 4pm` and `resets Oct 17, 8am`, its zone in brackets; Codex's `try again
//!   at 3:04 PM` and `try again at Oct 17th, 2026 8:00 AM`, or an older `try again in 2 days 3 hours`. Both say
//!   a time in their machine's own zone, the node's: one named that isn't the machine's isn't guessed at, and
//!   the reset is then unknown.

use std::path::PathBuf;
use std::sync::OnceLock;

use regex::{Captures, Regex};
use serde_json::{json, Value};

/// The most of the harness's words core takes (app.py's RunLimit).
const MAX_MESSAGE: usize = 1000;

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// An account out of usage, as core is told it.
#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub harness: String,
    /// When it resets, in unix seconds; None when the harness didn't say (or said it in another zone).
    pub resets_at: Option<i64>,
    /// The harness's own words.
    pub message: String,
}

impl Limit {
    pub fn json(&self) -> Value {
        json!({"harness": self.harness, "resets_at": self.resets_at, "message": self.message})
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).unwrap())
}

/// Whether the harness's words say its account hit a usage or spend limit.
pub fn said_limit(words: &str) -> bool {
    static LIMIT: OnceLock<Regex> = OnceLock::new();
    re(
        &LIMIT,
        r"(?i)hit your [^.·\n]{0,60}limit|usage limit|spend limit|out of (extra )?usage|credit limit|out of credits|(5-hour|weekly|session|opus|sonnet) limit reached",
    )
    .is_match(words)
}

/// A failed run's limit, if it stopped at one: its error, and its last `rate_limit_event` (Claude Code's).
pub fn of_run(harness: &str, error: Option<&str>, limits: Option<&Value>, now: i64) -> Option<Limit> {
    of_run_in(harness, error, limits, now, &Machine)
}

/// [`of_run`], the harness's own words for its limit counting too (its manifest's `[harness.limits]`, harnessmanifest.rs).
pub fn of_run_also(
    harness: &str,
    error: Option<&str>,
    limits: Option<&Value>,
    now: i64,
    also: &dyn Fn(&str) -> bool,
) -> Option<Limit> {
    of_run(harness, error, limits, now).or_else(|| {
        let words = error.unwrap_or_default().trim();
        (!words.is_empty() && also(words)).then(|| Limit {
            harness: harness.into(),
            resets_at: resets_at(words, now, &Machine),
            message: words.chars().take(MAX_MESSAGE).collect(),
        })
    })
}

fn of_run_in(harness: &str, error: Option<&str>, limits: Option<&Value>, now: i64, here: &dyn Zone) -> Option<Limit> {
    let words = error.unwrap_or_default().trim();
    let rejected = limits.filter(|l| l["status"] == "rejected");
    if rejected.is_none() && !said_limit(words) {
        return None;
    }
    let at = |l: &Value| l["resetsAt"].as_i64().or_else(|| l["resetsAt"].as_f64().map(|t| t as i64));
    let resets_at = rejected.and_then(at).or_else(|| resets_at(words, now, here));
    let message = if words.is_empty() {
        let which = rejected.and_then(|l| l["rateLimitType"].as_str()).unwrap_or("usage").replace('_', "-");
        format!("its {which} limit was reached")
    } else {
        words.to_string()
    };
    Some(Limit { harness: harness.into(), resets_at, message: message.chars().take(MAX_MESSAGE).collect() })
}

/// When the harness's words say its limit resets, in unix seconds.
fn resets_at(words: &str, now: i64, here: &dyn Zone) -> Option<i64> {
    static EPOCH: OnceLock<Regex> = OnceLock::new();
    static WALL: OnceLock<Regex> = OnceLock::new();
    static AFTER: OnceLock<Regex> = OnceLock::new();
    static PART: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(&EPOCH, r"(?i)limit reached\|(\d{9,11})").captures(words) {
        return c[1].parse().ok();
    }
    let wall = r"(?i)\b(?:resets?|try again at)\s+(?:at\s+)?(?:(?P<mon>jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(?P<day>\d{1,2})(?:st|nd|rd|th)?(?:,\s*(?P<year>\d{4}))?(?:,|\s+at)?\s+)?(?P<hour>\d{1,2})(?::(?P<minute>\d{2}))?\s*(?P<ampm>am|pm)\b(?:\s*\((?P<zone>[^)\s]+)\))?";
    if let Some(c) = re(&WALL, wall).captures(words) {
        return wall_time(&c, now, here);
    }
    let after =
        re(&AFTER, r"(?i)try again in ((?:\s*\d+\s*(?:days?|hours?|minutes?|mins?|seconds?|secs?)[\s,]*(?:and)?)+)")
            .captures(words)?;
    // checked: a while too long to say is no time at all
    let mut secs: i64 = 0;
    for p in re(&PART, r"(\d+)\s*([a-z])").captures_iter(&after[1].to_lowercase()) {
        let n: i64 = p[1].parse().ok()?;
        let unit = match &p[2] {
            "d" => 86400,
            "h" => 3600,
            "m" => 60,
            _ => 1,
        };
        secs = secs.checked_add(n.checked_mul(unit)?)?;
    }
    now.checked_add(secs)
}

/// A wall time the harness said, here: the next one when it gave no year (or no date).
fn wall_time(c: &Captures, now: i64, here: &dyn Zone) -> Option<i64> {
    if let (Some(named), Some(ours)) = (c.name("zone"), here.name()) {
        if named.as_str() != ours {
            return None;
        }
    }
    let hour: u32 = c["hour"].parse().ok()?;
    let minute: u32 = c.name("minute").map_or(Some(0), |m| m.as_str().parse().ok())?;
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    let hour = hour % 12 + if c["ampm"].eq_ignore_ascii_case("pm") { 12 } else { 0 };
    let (year, month, day) = here.date(now);
    let Some(mon) = c.name("mon") else {
        // a time alone: today's, or tomorrow's once today's is over an hour gone
        let t = here.epoch(Wall { year, month, day, hour, minute })?;
        return if t < now - 3600 { here.epoch(Wall { year, month, day: day + 1, hour, minute }) } else { Some(t) };
    };
    let month = MONTHS.iter().position(|m| mon.as_str().eq_ignore_ascii_case(m))? as u32 + 1;
    let day: u32 = c["day"].parse().ok().filter(|d| (1..=31).contains(d))?;
    if let Some(y) = c.name("year") {
        return here.epoch(Wall { year: y.as_str().parse().ok()?, month, day, hour, minute });
    }
    let t = here.epoch(Wall { year, month, day, hour, minute })?;
    if t < now - 86400 {
        here.epoch(Wall { year: year + 1, month, day, hour, minute })
    } else {
        Some(t)
    }
}

/// A wall time in a zone (a day past its month's end is the next month's).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wall {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
}

/// The machine's time zone, as its harnesses say times in it.
trait Zone {
    /// Its name (`Europe/Rome`), when that can be told.
    fn name(&self) -> Option<String>;
    /// (year, month, day) here at unix time `t`.
    fn date(&self, t: i64) -> (i32, u32, u32);
    /// A wall time here, in unix seconds.
    fn epoch(&self, w: Wall) -> Option<i64>;
}

/// The node's own zone: `TZ`, else `/etc/localtime` (macOS's and NixOS's link into a zoneinfo folder).
struct Machine;

#[cfg(unix)]
impl Zone for Machine {
    fn name(&self) -> Option<String> {
        let tz = std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').to_string()).filter(|t| !t.is_empty());
        let path = match tz {
            Some(t) if !t.starts_with('/') => return Some(t),
            Some(t) => PathBuf::from(t),
            None => std::fs::read_link("/etc/localtime").ok()?,
        };
        path.to_string_lossy().split_once("zoneinfo/").map(|(_, z)| z.to_string())
    }

    fn date(&self, t: i64) -> (i32, u32, u32) {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let t = t as libc::time_t;
        unsafe { libc::localtime_r(&t, &mut tm) };
        (tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32)
    }

    fn epoch(&self, w: Wall) -> Option<i64> {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = w.year - 1900;
        tm.tm_mon = w.month as i32 - 1;
        tm.tm_mday = w.day as i32;
        tm.tm_hour = w.hour as i32;
        tm.tm_min = w.minute as i32;
        tm.tm_isdst = -1; // whether summer time is on then: mktime knows
        let t = unsafe { libc::mktime(&mut tm) };
        (t != -1).then_some(t as i64)
    }
}

/// Windows: the machine's zone isn't read yet (MB-358), so no wall time is placed: a reset said in local time is
/// left unknown, as when the zone can't be told.
#[cfg(windows)]
impl Zone for Machine {
    fn name(&self) -> Option<String> {
        None
    }
    fn date(&self, _t: i64) -> (i32, u32, u32) {
        (1970, 1, 1)
    }
    fn epoch(&self, _w: Wall) -> Option<i64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zone at a fixed offset from UTC, by name.
    struct Fixed(&'static str, i64);

    /// Days since 1970-01-01 of a date (Howard Hinnant's days_from_civil), and back.
    fn days(y: i32, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let (m, d) = (m as i64, d as i64);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
    }

    fn civil(z: i64) -> (i32, u32, u32) {
        let z = z + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
        ((yoe + era * 400 + i64::from(m <= 2)) as i32, m as u32, d as u32)
    }

    impl Zone for Fixed {
        fn name(&self) -> Option<String> {
            Some(self.0.into())
        }
        fn date(&self, t: i64) -> (i32, u32, u32) {
            civil((t + self.1).div_euclid(86400))
        }
        fn epoch(&self, w: Wall) -> Option<i64> {
            Some(days(w.year, w.month, w.day) * 86400 + w.hour as i64 * 3600 + w.minute as i64 * 60 - self.1)
        }
    }

    /// A UTC time as unix seconds.
    fn utc(y: i32, m: u32, d: u32, h: i64, min: i64) -> i64 {
        days(y, m, d) * 86400 + h * 3600 + min * 60
    }

    const MAKASSAR: Fixed = Fixed("Asia/Makassar", 8 * 3600);
    const ROME: Fixed = Fixed("Europe/Rome", 2 * 3600); // in October, before the clocks go back

    #[test]
    fn claude_codes_reset_times_are_its_machines_wall_times() {
        // run 2242's words, and the resetsAt its rejected rate_limit_event gave: tomorrow's 1:40am
        let said = "You've hit your session limit · resets 1:40am (Asia/Makassar)";
        assert_eq!(resets_at(said, utc(2026, 10, 10, 15, 0), &MAKASSAR), Some(utc(2026, 10, 10, 17, 40)));
        // and today's, before then
        assert_eq!(resets_at(said, utc(2026, 10, 9, 15, 0), &MAKASSAR), Some(utc(2026, 10, 9, 17, 40)));
        // run 688's: a date ("Oct 7 at 3am")
        let said = "You've hit your weekly limit · resets Oct 7 at 3am (Asia/Makassar)";
        assert_eq!(resets_at(said, utc(2026, 10, 5, 0, 0), &MAKASSAR), Some(utc(2026, 10, 6, 19, 0)));
        // sr-nixos's (thread 11406): "Oct 17, 8am" in Rome
        let said = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit \
                    claude.ai/admin-settings/usage · your weekly limit resets Oct 17, 8am (Europe/Rome)";
        assert_eq!(resets_at(said, utc(2026, 10, 15, 9, 0), &ROME), Some(utc(2026, 10, 17, 6, 0)));
        // a date past this year's is next year's
        let said = "You've hit your weekly limit · resets Jan 2 at 9am (Europe/Rome)";
        assert_eq!(resets_at(said, utc(2026, 12, 30, 9, 0), &Fixed("Europe/Rome", 3600)), Some(utc(2027, 1, 2, 8, 0)));
        // the older words
        let said = "Claude usage limit reached. Your limit will reset at 3pm (Europe/London).";
        assert_eq!(
            resets_at(said, utc(2026, 10, 15, 9, 0), &Fixed("Europe/London", 3600)),
            Some(utc(2026, 10, 15, 14, 0))
        );
        assert_eq!(resets_at("Claude AI usage limit reached|1792216800", 0, &ROME), Some(1792216800));
        // a zone that isn't the machine's isn't guessed at
        assert_eq!(resets_at("You've hit your session limit · resets 1:40am (Asia/Makassar)", 0, &ROME), None);
    }

    #[test]
    fn codexs_reset_times_are_its_machines_wall_times_or_a_while() {
        let said = "You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit \
                    https://chatgpt.com/settings/usage to purchase more credits or try again at Oct 17th, 2026 8:00 AM.";
        assert_eq!(resets_at(said, utc(2026, 10, 15, 9, 0), &ROME), Some(utc(2026, 10, 17, 6, 0)));
        let said = "You've hit your usage limit. Try again at 3:04 PM.";
        assert_eq!(resets_at(said, utc(2026, 10, 15, 9, 0), &ROME), Some(utc(2026, 10, 15, 13, 4)));
        let said = "You've hit your usage limit. Try again in 2 days 3 hours 4 minutes.";
        assert_eq!(resets_at(said, 1000, &ROME), Some(1000 + 2 * 86400 + 3 * 3600 + 4 * 60));
        assert_eq!(resets_at("You've hit your usage limit. Try again later.", 1000, &ROME), None);
        // a while too long to say, or a day no month has: no time, never a panic or a wrapped one
        let said = "You've hit your usage limit. Try again in 99999999999999999 days 9223372036854775807 seconds.";
        assert_eq!(resets_at(said, 1000, &ROME), None);
        assert_eq!(resets_at("You've hit your usage limit. Try again in 1 second.", i64::MAX, &ROME), None);
        assert_eq!(resets_at("You've hit your usage limit. Try again at Oct 99th, 2026 8:00 AM.", 1000, &ROME), None);
    }

    #[test]
    fn a_limit_is_a_rejected_event_or_the_harnesses_words_never_a_servers_429() {
        for said in [
            "You've hit your session limit · resets 1:40am (Asia/Makassar)",
            "You've hit your monthly spend limit · raise it at claude.ai/settings/usage · your session limit resets 7pm (Asia/Makassar)",
            "You've hit your org's monthly spend limit · run /usage-credits to raise it",
            "Claude AI usage limit reached|1792216800",
            "5-hour limit reached ∙ resets 3pm",
            "You've hit your usage limit. Try again at 3:04 PM.",
        ] {
            assert!(said_limit(said), "{said}");
        }
        for said in [
            "API Error: Rate limit reached for requests",
            r#"API Error: 429 {"type":"error","error":{"type":"rate_limit_error","message":"Number of requests has exceeded your rate limit"}}"#,
            "Not logged in · Please run /login",
            "There's an issue with the selected model (sonnet-5.5).",
            "the session ended without a result",
        ] {
            assert!(!said_limit(said), "{said}");
            assert_eq!(of_run_in("claude", Some(said), None, 0, &ROME), None);
        }
        // a rejected event: its resetsAt, whatever the words say
        let event = json!({"status": "rejected", "resetsAt": 1791429600, "rateLimitType": "five_hour"});
        let said = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit \
                    claude.ai/admin-settings/usage · your session limit resets 1:40pm (Asia/Makassar)";
        let limit = of_run_in("claude", Some(said), Some(&event), 0, &ROME).unwrap();
        assert_eq!(limit, Limit { harness: "claude".into(), resets_at: Some(1791429600), message: said.into() });
        assert_eq!(limit.json(), json!({"harness": "claude", "resets_at": 1791429600, "message": said}));
        let quiet = of_run_in("claude", Some(""), Some(&event), 0, &ROME).unwrap();
        assert_eq!(quiet.message, "its five-hour limit was reached");
        // an allowed one isn't a limit
        let allowed = json!({"status": "allowed_warning", "resetsAt": 1791429600});
        assert_eq!(of_run_in("claude", Some("boom"), Some(&allowed), 0, &ROME), None);
        // the words, cut to what core takes
        let long = format!("You've hit your session limit · {}", "é".repeat(2000));
        assert_eq!(of_run_in("claude", Some(&long), None, 0, &ROME).unwrap().message.chars().count(), MAX_MESSAGE);
    }

    #[test]
    fn the_machines_own_zone_turns_its_wall_times_both_ways() {
        let now = 1792216800;
        let (year, month, day) = Machine.date(now);
        let noon = Machine.epoch(Wall { year, month, day, hour: 12, minute: 0 }).unwrap();
        assert_eq!(Machine.date(noon), (year, month, day));
        assert!((noon - now).abs() < 86400 + 3600, "{noon} {now}");
        // a day past the month's end is the next month's first
        let next = Machine.epoch(Wall { year: 2026, month: 10, day: 32, hour: 12, minute: 0 }).unwrap();
        assert_eq!(Machine.date(next), (2026, 11, 1));
    }
}
