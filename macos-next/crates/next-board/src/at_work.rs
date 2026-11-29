//! VEL-145: who's in a thread and who's at work in it, as the Mac's thread view shows them.
//!
//! - **Present** (Presence.swift's PresenceRow, at the thread's top): the agents in it now, the active ones first, each
//!   until its `until` passes; as many faces as fit (six at most), then "+N", and a summary of who's here.
//! - **At work** (ThreadStatus.swift's ThreadStatusSet, above the reply box): the thread's status lines and its runs as
//!   one set. A run keeps its own row with Stop (WorkingRow); a line without a run row is a face and a few words. One
//!   shows as its row; more fold into a pill that counts them by kind, most urgent first.
//!
//! Plain functions over core's own types, so the rules are tested without a window.

use std::collections::BTreeSet;

use crate::{StatusLine, pb};

pub use pb::{Presence, Run};

// ---------------------------------------------------------------- present

/// Active (reading, posting or working here), not only watching with its session open (Presence.isActive).
pub fn is_active(p: &Presence) -> bool {
    p.state.as_known() != Some(pb::presence::State::STATE_WATCHING)
}

/// whose a presence is: their handle (core's MemberRef name)
pub fn handle(p: &Presence) -> String {
    p.member.as_option().map(|m| m.name.clone()).unwrap_or_default()
}

/// their member id, when core sent one
pub fn member_id(p: &Presence) -> String {
    p.member.as_option().map(|m| m.id.clone()).unwrap_or_default()
}

/// Who's here now, the active ones first, each group in core's order (PresenceRow.ordered): one whose `until` has
/// passed has gone. One without an `until` stays until core says otherwise.
pub fn here(present: &[Presence], now: i64) -> Vec<Presence> {
    let stays = |p: &&Presence| p.until.as_option().is_none_or(|u| u.seconds > now);
    let (active, watching): (Vec<&Presence>, Vec<&Presence>) = present.iter().filter(stays).partition(|p| is_active(p));
    active.into_iter().chain(watching).cloned().collect()
}

/// When the next face goes by itself (its `until`), for a redraw then; None: none will.
pub fn next_gone(present: &[Presence], now: i64) -> Option<i64> {
    present.iter().filter_map(|p| p.until.as_option().map(|u| u.seconds)).filter(|u| *u > now).min()
}

/// The faces to try, most first: all of them up to six, then four, two and one, each with the rest as "+N"
/// (PresenceRow.faceCounts).
pub fn face_counts(count: usize) -> Vec<usize> {
    let most = count.min(6);
    let mut out = vec![most];
    out.extend([4, 2, 1].into_iter().filter(|n| *n < most));
    out
}

/// "loupe: reading" (Presence.label): their name and what they're doing, else "here".
pub fn label(p: &Presence, name: &str) -> String {
    let doing = p.doing.as_deref().filter(|d| !d.is_empty()).unwrap_or("here");
    format!("{name}: {doing}")
}

/// One active: what it's doing. Several: up to three named, else two and the rest counted ("loupe, cairn and 9 more
/// are here"); none active: who's watching (PresenceRow.summary). `name` gives each one's name.
pub fn summary(here: &[Presence], name: impl Fn(&Presence) -> String) -> String {
    let active: Vec<&Presence> = here.iter().filter(|p| is_active(p)).collect();
    match active.len() {
        1 => label(active[0], &name(active[0])),
        0 if here.len() == 1 => format!("{} is watching", name(&here[0])),
        0 => format!("{} watching", here.len()),
        2..=3 => format!("{} are here", active.iter().map(|p| name(p)).collect::<Vec<_>>().join(", ")),
        n => format!("{} and {} more are here", active[..2].iter().map(|p| name(p)).collect::<Vec<_>>().join(", "), n - 2),
    }
}

// ---------------------------------------------------------------- runs

/// running, or stopping (AgentRun.isActive): the runs a thread shows a row for
pub fn run_active(r: &Run) -> bool {
    matches!(r.state.as_known(), Some(pb::run::State::STATE_RUNNING) | Some(pb::run::State::STATE_CANCELLING))
}

pub fn run_running(r: &Run) -> bool {
    r.state.as_known() == Some(pb::run::State::STATE_RUNNING)
}

/// whose a run is: the agent's handle
pub fn run_handle(r: &Run) -> String {
    r.agent.as_option().map(|m| m.name.clone()).unwrap_or_default()
}

pub fn run_member_id(r: &Run) -> String {
    r.agent.as_option().map(|m| m.id.clone()).unwrap_or_default()
}

pub fn run_thread(r: &Run) -> Option<String> {
    r.channel.as_option().map(|t| t.id.clone()).filter(|t| !t.is_empty())
}

fn started(r: &Run) -> i64 {
    r.started_at.as_option().map(|t| t.seconds).unwrap_or(0)
}

/// What it's doing (AgentRun.headline): "Stopping loupe…" while it stops, "loupe: Running the tests" with its
/// activity's first line, else "loupe is working on this…". `name` is the agent's name.
pub fn headline(r: &Run, name: &str) -> String {
    if r.state.as_known() == Some(pb::run::State::STATE_CANCELLING) {
        return format!("Stopping {name}…");
    }
    // its first line only: a node can report a run's latest text, reasoning and all
    match r.activity.as_deref().and_then(|a| a.lines().next()).map(str::trim).filter(|l| !l.is_empty()) {
        Some(line) => format!("{name}: {line}"),
        None => format!("{name} is working on this…"),
    }
}

/// How long it's been going (Fmt.timecode): "7:12", "1:07:12".
pub fn timecode(seconds: i64) -> String {
    let s = seconds.max(0);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn steps_words(r: &Run) -> Option<String> {
    r.steps.filter(|n| *n > 0).map(|n| if n == 1 { "1 step".into() } else { format!("{n} steps") })
}

/// Under the headline (WorkingRow.detail): "14 of ~40 min · 29 steps" against its estimate, else "7:12 · 29 steps".
pub fn detail(r: &Run, pace: Option<&Pace>, now: i64) -> String {
    let end = r.finished_at.as_option().map(|t| t.seconds).unwrap_or(now);
    let first = match pace {
        Some(p) => p.label(),
        None => timecode(end - started(r)),
    };
    std::iter::once(first).chain(steps_words(r)).collect::<Vec<_>>().join(" · ")
}

/// The runs as their events say (LiveRuns.merged): each one heard replaces the one with its id, and stays only while
/// it's running or stopping; oldest first.
pub fn merged(runs: &[Run], news: &[Run]) -> Vec<Run> {
    let mut out = runs.to_vec();
    for run in news {
        out.retain(|r| r.id != run.id);
        if run_active(run) {
            out.push(run.clone());
        }
    }
    out.sort_by_key(started);
    out
}

// ---------------------------------------------------------------- estimates (Estimate.swift)

/// "about 40 min", "~25 minutes", "around 20–30 min" (the longer end), "(~1 h)", "about an hour", in minutes; the last
/// one if there are several. A hedge (about, around, roughly, ~, ≈) is needed: "stopped after 30 minutes" isn't one.
pub fn minutes_in(text: &str) -> Option<f64> {
    use std::sync::OnceLock;
    static PATTERN: OnceLock<regex::Regex> = OnceLock::new();
    let re = PATTERN.get_or_init(|| {
        regex::Regex::new(
            r"(?i)(?:about|around|roughly|~|≈)\s*(an?|\d+(?:\.\d+)?)(?:\s*(?:–|-|to)\s*(\d+(?:\.\d+)?))?\s*(minutes?|mins?|min|hours?|hrs?|h)\b",
        )
        .expect("the estimate pattern")
    });
    let m = re.captures_iter(text).last()?;
    let first = m.get(1)?.as_str().to_lowercase();
    let upper = m.get(2).and_then(|u| u.as_str().parse::<f64>().ok());
    let n = upper.or_else(|| if first.starts_with('a') { Some(1.) } else { first.parse().ok() })?;
    if n <= 0. {
        return None;
    }
    let minutes = if m.get(3)?.as_str().to_lowercase().starts_with('h') { n * 60. } else { n };
    // a run's, so a week at most
    (minutes <= 7. * 24. * 60.).then_some(minutes)
}

/// When the run said it would be done (Estimate.end): its agent's latest post in the thread since it started that
/// gives an estimate, plus that estimate. `posts` are (author's handle, when, words), oldest first.
pub fn end_of<'a>(r: &Run, posts: impl DoubleEndedIterator<Item = (&'a str, i64, String)>) -> Option<i64> {
    let (who, from) = (run_handle(r), started(r) - 5);
    for (author, at, words) in posts.rev() {
        if author == who
            && at >= from
            && let Some(m) = minutes_in(&words)
        {
            return Some(at + (m * 60.) as i64);
        }
    }
    None
}

/// A run against its estimate (RunPace): "14 of ~40 min", and late once it's past one and a half times it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pace {
    pub elapsed: f64,
    pub total: f64,
}

impl Pace {
    pub fn new(r: &Run, end: Option<i64>, now: i64) -> Option<Pace> {
        let end = end?;
        let start = started(r);
        if end <= start {
            return None;
        }
        let stop = r.finished_at.as_option().map(|t| t.seconds).unwrap_or(now);
        Some(Pace { elapsed: (stop - start).max(0) as f64, total: (end - start) as f64 })
    }

    pub fn fraction(&self) -> f64 {
        (self.elapsed / self.total).min(1.)
    }

    pub fn late(&self) -> bool {
        self.elapsed > self.total * 1.5
    }

    pub fn label(&self) -> String {
        let of = format!("{} of ~{} min", (self.elapsed / 60.) as i64, ((self.total / 60.).round() as i64).max(1));
        if self.late() { format!("{of}, running long") } else { of }
    }
}

// ---------------------------------------------------------------- the set above the reply box

/// A line's kind as the pill counts it, most urgent first: late with what it said it'd report, gone quiet (maybe
/// stuck), its machine offline; then waiting on someone; then at work (StatusKind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Late,
    Stuck,
    Offline,
    Waiting,
    Working,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Late, Kind::Stuck, Kind::Offline, Kind::Waiting, Kind::Working];

    pub fn of(l: &StatusLine) -> Kind {
        match l.state.to_i32() {
            4 => Kind::Late,
            2 => Kind::Stuck,
            5 => Kind::Offline,
            3 => Kind::Waiting,
            _ => Kind::Working,
        }
    }

    /// someone may need to look
    pub fn warm(self) -> bool {
        self < Kind::Waiting
    }

    /// "2 late", "1 offline", "6 working"
    pub fn count(self, n: usize) -> String {
        let word = match self {
            Kind::Late => "late",
            Kind::Stuck => "stuck",
            Kind::Offline => "offline",
            Kind::Waiting => "waiting",
            Kind::Working => "working",
        };
        format!("{n} {word}")
    }
}

/// a status line's member's handle
pub fn line_handle(l: &StatusLine) -> String {
    l.member.as_option().map(|m| m.name.clone()).unwrap_or_default()
}

pub fn line_member_id(l: &StatusLine) -> String {
    l.member.as_option().map(|m| m.id.clone()).unwrap_or_default()
}

fn line_run(l: &StatusLine) -> Option<&str> {
    l.run.as_option().map(|r| r.id.as_str()).filter(|r| !r.is_empty())
}

/// stuck, late, or its machine gone: someone may need to look (StatusLine.warm)
pub fn line_warm(l: &StatusLine) -> bool {
    Kind::of(l).warm()
}

/// What's going on in a thread above its reply box, as one set (ThreadStatusSet): the status lines without a run row,
/// and the runs with their own rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    /// the lines without a run row, in core's order
    pub lines: Vec<StatusLine>,
    /// the runs going on, oldest first
    pub runs: Vec<Run>,
    /// all the thread's lines, for the runs that have one
    pub status: Vec<StatusLine>,
}

impl Set {
    pub fn new(status: Vec<StatusLine>, runs: Vec<Run>) -> Set {
        let runs: Vec<Run> = runs.into_iter().filter(run_active).collect();
        let lines = status.iter().filter(|l| line_run(l).is_none_or(|id| !runs.iter().any(|r| r.id == id))).cloned().collect();
        Set { lines, runs, status }
    }

    pub fn count(&self) -> usize {
        self.lines.len() + self.runs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    /// more than one: they fold into the pill
    pub fn folds(&self) -> bool {
        self.count() > 1
    }

    /// a run's own status line, when it has one
    pub fn line(&self, r: &Run) -> Option<&StatusLine> {
        self.status.iter().find(|l| line_run(l) == Some(r.id.as_str()))
    }

    /// a run is at work unless its line says it's stuck, offline or late
    pub fn kind(&self, r: &Run) -> Kind {
        self.line(r).map(Kind::of).filter(|k| k.warm()).unwrap_or(Kind::Working)
    }

    /// each one as listed (the lines, then the runs): what it is, its kind and whose it is
    fn all(&self) -> Vec<(String, Kind, String)> {
        let lines = self.lines.iter().map(|l| (format!("line {}", line_handle(l)), Kind::of(l), line_handle(l)));
        let runs = self.runs.iter().map(|r| (format!("run {}", r.id), self.kind(r), run_handle(r)));
        lines.chain(runs).collect()
    }

    /// how many of each kind there are, most urgent first
    pub fn counts(&self) -> Vec<(Kind, usize)> {
        let kinds: Vec<Kind> = self.all().into_iter().map(|(_, k, _)| k).collect();
        Kind::ALL.into_iter().map(|k| (k, kinds.iter().filter(|x| **x == k).count())).filter(|(_, n)| *n > 0).collect()
    }

    /// "2 late · 2 waiting · 6 working": what the pill says
    pub fn summary(&self) -> String {
        self.counts().into_iter().map(|(k, n)| k.count(n)).collect::<Vec<_>>().join(" · ")
    }

    /// the most urgent kind there is: the pill takes its tint
    pub fn urgent(&self) -> Option<Kind> {
        self.all().into_iter().map(|(_, k, _)| k).min()
    }

    /// whose faces the pill shows: the most urgent first, each once
    pub fn handles(&self) -> Vec<String> {
        let mut by: Vec<(Kind, usize, String)> = self.all().into_iter().enumerate().map(|(i, (_, k, h))| (k, i, h)).collect();
        by.sort();
        let mut out: Vec<String> = vec![];
        for (_, _, h) in by {
            if !out.contains(&h) {
                out.push(h);
            }
        }
        out
    }

    /// a face's member id, by its handle, from the lines and runs
    pub fn member_id(&self, handle: &str) -> String {
        let from_lines = self.status.iter().find(|l| line_handle(l) == handle).map(line_member_id);
        let from_runs = || self.runs.iter().find(|r| run_handle(r) == handle).map(run_member_id);
        from_lines.filter(|id| !id.is_empty()).or_else(from_runs).unwrap_or_default()
    }

    /// which lines there are and the kind of each: an open pill stays open until this changes
    pub fn key(&self) -> BTreeSet<String> {
        self.all().into_iter().map(|(id, k, _)| format!("{id} {k:?}")).collect()
    }

    /// the run ⌘. stops from these rows: the first running one (ThreadView.swift's `.stopAgent`)
    pub fn running(&self) -> Option<&Run> {
        self.runs.iter().find(|r| run_running(r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn from<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> T {
        serde_json::from_value(v).unwrap()
    }

    fn agent(i: usize, active: bool, until: i64) -> Presence {
        from(json!({"member": {"id": format!("mem_{i}"), "name": format!("agent{i}")},
                    "state": if active { "STATE_ACTIVE" } else { "STATE_WATCHING" },
                    "doing": if active { Some("reading") } else { None },
                    "until": jiff_free_time(until)}))
    }

    /// a Timestamp as JSON writes it, without a date library: seconds since 1970 as RFC 3339
    fn jiff_free_time(s: i64) -> String {
        let (days, rest) = (s.div_euclid(86_400), s.rem_euclid(86_400));
        // civil-from-days (Howard Hinnant's algorithm)
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
    }

    fn name(p: &Presence) -> String {
        handle(p)
    }

    #[test]
    fn the_active_come_first_and_the_gone_are_left_out() {
        let present = vec![agent(1, false, 2_000), agent(2, true, 2_000), agent(3, true, 500), agent(4, true, 2_000)];
        let order: Vec<String> = here(&present, 1_000).iter().map(handle).collect();
        assert_eq!(order, ["agent2", "agent4", "agent1"]);
        assert_eq!(next_gone(&present, 1_000), Some(2_000));
        assert!(here(&present, 2_000).is_empty(), "all gone at their until");
    }

    #[test]
    fn faces_up_to_six_then_fewer_as_the_room_goes() {
        assert_eq!(face_counts(1), [1]);
        assert_eq!(face_counts(3), [3, 2, 1]);
        assert_eq!(face_counts(6), [6, 4, 2, 1]);
        assert_eq!(face_counts(12), [6, 4, 2, 1]);
    }

    #[test]
    fn the_summary_names_two_and_counts_the_rest() {
        let a = |i| agent(i, true, 2_000);
        assert_eq!(summary(&[a(1)], name), "agent1: reading");
        assert_eq!(summary(&(1..=3).map(a).collect::<Vec<_>>(), name), "agent1, agent2, agent3 are here");
        assert_eq!(summary(&(1..=11).map(a).collect::<Vec<_>>(), name), "agent1, agent2 and 9 more are here");
        assert_eq!(summary(&[agent(1, false, 2_000), agent(2, false, 2_000)], name), "2 watching");
        assert_eq!(summary(&[agent(1, false, 2_000)], name), "agent1 is watching");
        let mut quiet = a(5);
        quiet.doing = None;
        assert_eq!(label(&quiet, "agent5"), "agent5: here");
    }

    fn run(id: u32, who: &str, state: &str, started: i64) -> Run {
        from(json!({"id": format!("run_{id}"), "agent": {"id": format!("mem_{id}"), "name": who}, "state": state,
                    "startedAt": jiff_free_time(started)}))
    }

    fn line(who: &str, state: &str, run: Option<u32>) -> StatusLine {
        let mut v = json!({"member": {"id": format!("mem_{who}"), "name": who}, "state": state});
        if let Some(r) = run {
            v["run"] = json!({"id": format!("run_{r}")});
        }
        from(v)
    }

    #[test]
    fn a_runs_words() {
        let mut r = run(1, "loupe", "STATE_RUNNING", 1_000);
        assert_eq!(headline(&r, "loupe"), "loupe is working on this…");
        r.activity = Some("Running the tests\nand more reasoning".into());
        assert_eq!(headline(&r, "loupe"), "loupe: Running the tests");
        r.steps = Some(29);
        assert_eq!(detail(&r, None, 1_432), "7:12 · 29 steps");
        assert_eq!(detail(&r, None, 1_000 + 3_725), "1:02:05 · 29 steps");
        r.steps = Some(1);
        assert_eq!(detail(&r, None, 1_010), "0:10 · 1 step");
        r.state = pb::run::State::STATE_CANCELLING.into();
        assert_eq!(headline(&r, "loupe"), "Stopping loupe…");
    }

    #[test]
    fn estimates_and_pace() {
        assert_eq!(minutes_in("About 40 min, then stills"), Some(40.));
        assert_eq!(minutes_in("around 20–30 min"), Some(30.));
        assert_eq!(minutes_in("first head (~1 h)"), Some(60.));
        assert_eq!(minutes_in("about an hour"), Some(60.));
        assert_eq!(minutes_in("stopped after 30 minutes"), None, "no hedge, no estimate");
        assert_eq!(minutes_in("about 1e19 min"), None);
        let r = run(1, "loupe", "STATE_RUNNING", 1_000);
        let posts = [("loupe", 900, "about 5 min".to_string()), ("james", 1_100, "about 90 min".to_string()), ("loupe", 1_200, "about 40 min".to_string())];
        let end = end_of(&r, posts.iter().map(|(a, t, w)| (*a, *t, w.clone())));
        assert_eq!(end, Some(1_200 + 2_400), "its own latest post since it started");
        let pace = Pace::new(&r, end, 1_000 + 14 * 60).unwrap();
        assert_eq!(pace.label(), "14 of ~43 min");
        assert_eq!(detail(&r, Some(&pace), 1_000 + 14 * 60), "14 of ~43 min");
        let long = Pace::new(&r, end, 1_000 + 70 * 60).unwrap();
        assert!(long.late() && long.label().ends_with(", running long"));
        assert_eq!(long.fraction(), 1.);
    }

    #[test]
    fn runs_merge_as_their_events_say() {
        let a = run(1, "a", "STATE_RUNNING", 10);
        let b = run(2, "b", "STATE_RUNNING", 5);
        let now = merged(std::slice::from_ref(&a), std::slice::from_ref(&b));
        assert_eq!(now.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["run_2", "run_1"], "oldest first");
        let done = run(1, "a", "STATE_DONE", 10);
        assert_eq!(merged(&now, &[done]).len(), 1, "a run that ended goes");
    }

    #[test]
    fn nobody_one_and_several() {
        assert!(Set::new(vec![], vec![]).is_empty(), "nobody: nothing");
        let one = Set::new(vec![line("loupe", "STATE_WORKING", Some(1))], vec![run(1, "loupe", "STATE_RUNNING", 0)]);
        assert_eq!((one.count(), one.folds(), one.lines.len()), (1, false, 0), "a run's own line is its row's, not another");
        assert_eq!(one.running().map(|r| r.id.as_str()), Some("run_1"));
        let several = Set::new(
            vec![line("typesinbox", "STATE_OVERDUE", None), line("cairn", "STATE_QUIET", Some(2)), line("shipwright", "STATE_WAITING", None)],
            vec![run(1, "loupe", "STATE_RUNNING", 0), run(2, "cairn", "STATE_RUNNING", 0), run(3, "old", "STATE_DONE", 0)],
        );
        assert_eq!(several.count(), 4, "two lines without a run, two runs; a finished run isn't shown");
        assert!(several.folds());
        assert_eq!(several.kind(&several.runs[1]), Kind::Stuck, "a run whose line says quiet is stuck");
        assert_eq!(several.summary(), "1 late · 1 stuck · 1 waiting · 1 working");
        assert_eq!(several.urgent(), Some(Kind::Late));
        assert_eq!(several.handles()[..2], ["typesinbox".to_string(), "cairn".to_string()]);
        assert_eq!(several.member_id("loupe"), "mem_1");
        assert!(several.key().contains("run run_2 Stuck"));
    }
}
