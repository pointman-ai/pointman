//! VEL-105 step 7 (dd-machines): Machines' Fix, as the Swift app's UpkeepModel (ios/MessageBoard/Support/MachineParts.swift).
//! A part's fix (its row's Update, Sign in or Restart), or Fix all N, is one FixHealth: a job for each thing each part
//! needs, all or none. Each job is then followed with GetJob every 2 s for up to 5 min. What each row says meanwhile
//! ("Updating…", the job's own words, then "Done" or what went wrong) is kept by the board, by the row's key, so it
//! outlives Machines reading the board again (Swift: thread 1018 [3594]) and the panel closing. A sign-in's job answers
//! with the page to open (`Board::take_fix_link`). Check now is CheckHealth, then the parts are read again 8 s later.
//!
//! A credential (an extension's `[[credentials]]`) isn't fixed by a job: its Add opens the store sheet on its form
//! (ext_forms.rs). Who may fix what is core's rule, as Swift's `canFix`: a sign-in that's someone's is theirs alone, the
//! rest is the workspace's owners' and admins'.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::pb;

/// GetJob is asked this often while a fix's job goes on (UpkeepModel.follow)
pub const FOLLOW_EVERY: Duration = Duration::from_secs(2);
/// and this many times (5 min), then the row says it's still going
pub const FOLLOW_TRIES: usize = 150;
/// Check now: the parts are read again this long after core is asked
pub const CHECK_AFTER: Duration = Duration::from_secs(8);

// ---------------------------------------------------------------- Swift's words

pub const NO_JOB: &str = "Core didn't start a fix for it";
pub const DONE: &str = "Done";
pub const DIDNT_WORK: &str = "It didn't work";
pub const STILL_GOING: &str = "Still going: check back soon";
pub const SIGN_IN_OPENED: &str = "Finish signing in, in the page that opened";
pub const CHECK_NOW: &str = "Check now";

/// What a row says while its fix starts (UpkeepModel.doing).
pub fn doing(action: &str) -> &'static str {
    match action {
        "update" => "Updating…",
        "auth" => "Getting the sign-in page…",
        "restart" => "Restarting…",
        _ => "Working…",
    }
}

/// "Fix all 3", over Updates and sign-ins
pub fn fix_all(n: usize) -> String {
    format!("Fix all {n}")
}

/// A credential's Add before its machine has said what the form is (UpkeepRow.fix's notice).
pub fn form_not_said(machine: &str, title: &str) -> String {
    format!("{machine} hasn't said what {title} needs yet: try again in a minute")
}

/// Its button's title (PartNeed.verb): Add for a credential, which a person fills in; else Update, Sign in, Restart.
pub fn verb(kind: &str, action: &str) -> String {
    if kind == "credential" {
        return "Add".into();
    }
    match action {
        "update" => "Update".into(),
        "auth" => "Sign in".into(),
        "restart" => "Restart".into(),
        a => {
            let mut c = a.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        }
    }
}

/// Keep awake's row for a machine whose node is too old to change it: "Update mac-m4's node" (KeepAwakeViews.swift's
/// updateRow), and the line under it when the node can't be updated from here.
pub fn update_node_title(machine: &str) -> String {
    format!("Update {machine}'s node")
}
pub fn runs_version(version: &str) -> String {
    format!("It runs v{version}.")
}

// ---------------------------------------------------------------- a fix

/// The actions a fix can ask core for (FixHealthRequest.Fix.action: update, auth, restart). A check is Check now's.
pub const FIXABLE: [&str; 3] = ["update", "auth", "restart"];

/// One part's fix: the part on its machine, and everything it needs in core's words (`update`, `auth`, `restart`): an
/// update and the restart after it are one row and one fix (PartNeed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub machine: String,
    pub part: String,
    pub actions: Vec<String>,
}

impl Fix {
    /// its row's key
    pub fn key(&self) -> String {
        key(&self.machine, &self.part)
    }

    /// whether it asks core for anything FixHealth takes (a part that only needs a check doesn't: that's Check now's)
    pub fn fixable(&self) -> bool {
        fixable(&self.actions)
    }

    /// the action that names it
    pub fn action(&self) -> &str {
        lead(&self.actions)
    }
}

/// A row's key: "mac-m4/harness/claude" (PartNeed.id).
pub fn key(machine: &str, part: &str) -> String {
    format!("{machine}/{part}")
}

/// The action that names a part's fix: a sign-in first, then an update, then a restart (PartNeed.action).
pub fn lead<S: AsRef<str>>(actions: &[S]) -> &str {
    for a in ["auth", "update", "restart"] {
        if actions.iter().any(|x| x.as_ref() == a) {
            return a;
        }
    }
    actions.first().map(|a| a.as_ref()).unwrap_or("")
}

/// Whether any of these is something FixHealth takes (update, auth, restart).
pub fn fixable<S: AsRef<str>>(actions: &[S]) -> bool {
    actions.iter().any(|a| FIXABLE.contains(&a.as_ref()))
}

/// Whether you may fix it (UpkeepModel.canFix): something failing with nothing to do has no fix, nor has a part that
/// only needs a check (core's FixHealth takes no check, and Swift's button for one gets core's refusal); a sign-in
/// that's someone's (`person`, a handle) is theirs alone; the rest is the workspace's owners' and admins' (`owns`).
pub fn can_fix<S: AsRef<str>>(actions: &[S], person: Option<&str>, me: &str, owns: bool) -> bool {
    if !fixable(actions) {
        return false;
    }
    if lead(actions) == "auth"
        && let Some(p) = person
    {
        return p.trim_start_matches('@').eq_ignore_ascii_case(me.trim_start_matches('@'));
    }
    owns
}

/// A part's needs as core's words (`update`, `auth`, `restart`, `check`).
pub fn needs_of(p: &pb::health::Part) -> Vec<String> {
    use pb::health::Action::*;
    p.needs
        .iter()
        .filter_map(|a| match a.as_known()? {
            ACTION_UPDATE => Some("update"),
            ACTION_AUTH => Some("auth"),
            ACTION_RESTART => Some("restart"),
            ACTION_CHECK => Some("check"),
            _ => None,
        })
        .map(str::to_string)
        .collect()
}

/// A machine's node, when it needs an update you may do (Keep awake's update row: KeepAwakeViews.swift's nodeUpdate,
/// with `canFix`): its fix, and its line ("0.4.11 → 0.4.12, then a restart").
pub fn node_update(health: &[pb::Health], machine: &str, me: &str, owns: bool) -> Option<(Fix, String)> {
    let h = health.iter().find(|h| h.machine.as_option().is_some_and(|m| m.name == machine))?;
    let p = h.parts.iter().find(|p| p.kind == "node")?;
    let actions = needs_of(p);
    if lead(&actions) != "update" || !can_fix(&actions, None, me, owns) {
        return None;
    }
    let then = if actions.iter().any(|a| a == "restart") { ", then a restart" } else { "" };
    let line = match (&p.version, &p.latest) {
        (Some(v), Some(l)) if v != l => format!("{v} → {l}{then}"),
        _ => p.why.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| "Out of date".into()),
    };
    Some((Fix { machine: machine.into(), part: p.id.clone(), actions }, line))
}

// ---------------------------------------------------------------- core's answers

/// FixHealth's request: a fix for each thing each part needs that core takes (update, auth, restart), by the machine's
/// name.
pub fn fix_request(fixes: &[Fix]) -> Value {
    let list: Vec<Value> = fixes
        .iter()
        .flat_map(|f| {
            f.actions
                .iter()
                .filter(|a| FIXABLE.contains(&a.as_str()))
                .map(move |a| json!({"machine": {"name": f.machine}, "part": f.part, "action": format!("ACTION_{}", a.to_uppercase())}))
        })
        .collect();
    json!({"fixes": list})
}

/// A job a fix (or a check) sent a node (HealthJob): the job, its machine, and the part it's for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthJob {
    pub job: String,
    pub machine: String,
    pub part: Option<String>,
}

/// FixHealth's (or CheckHealth's) `jobs`: those with a job and a machine (BoardV1.HealthJob).
pub fn jobs_of(v: &Value) -> Vec<HealthJob> {
    let Some(list) = v["jobs"].as_array() else { return vec![] };
    list.iter()
        .filter_map(|j| {
            let job = j["job"]["id"].as_str().filter(|s| !s.is_empty())?.to_string();
            let m = &j["machine"];
            let machine = m["name"].as_str().filter(|s| !s.is_empty()).or_else(|| m["id"].as_str().filter(|s| !s.is_empty()))?.to_string();
            Some(HealthJob { job, machine, part: j["part"].as_str().map(str::to_string) })
        })
        .collect()
}

/// The fix a job is for: its machine and part, else its part alone (a job can name the machine by its node), else the
/// only one asked (UpkeepModel.row(for:in:)).
pub fn row_for<'a>(job: &HealthJob, fixes: &'a [Fix]) -> Option<&'a Fix> {
    let part = job.part.as_deref();
    fixes
        .iter()
        .find(|f| f.machine == job.machine && Some(f.part.as_str()) == part)
        .or_else(|| fixes.iter().find(|f| Some(f.part.as_str()) == part))
        .or_else(|| if fixes.len() == 1 { fixes.first() } else { None })
}

/// What a job is now, from GetJob's `job`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobNow {
    /// queued or running, with its own words when it has some
    Going(Option<String>),
    /// done: its words, and the page a sign-in's job answers with
    Done { words: Option<String>, link: Option<String> },
    /// failed or cancelled, with its words
    Failed(Option<String>),
}

impl JobNow {
    /// GetJob's `job` (its state, message and result).
    pub fn of(job: &Value) -> JobNow {
        let words = job["message"].as_str().filter(|m| !m.is_empty()).map(str::to_string);
        match job["state"].as_str().unwrap_or_default() {
            "STATE_DONE" => JobNow::Done { words, link: link_of(&job["result"]) },
            "STATE_FAILED" | "STATE_CANCELLED" => JobNow::Failed(words),
            _ => JobNow::Going(words),
        }
    }

    /// What its row says now (UpkeepModel.follow); None: it goes on with no words of its own, so the row keeps its own.
    pub fn progress(&self) -> Option<Progress> {
        Some(match self {
            JobNow::Going(None) => return None,
            JobNow::Going(Some(w)) => Progress { words: w.clone(), running: true, failed: false },
            JobNow::Done { link: Some(_), .. } => Progress { words: SIGN_IN_OPENED.into(), running: false, failed: false },
            JobNow::Done { words, .. } => Progress { words: words.clone().unwrap_or_else(|| DONE.into()), running: false, failed: false },
            JobNow::Failed(w) => Progress { words: w.clone().unwrap_or_else(|| DIDNT_WORK.into()), running: false, failed: true },
        })
    }
}

/// The page a job's result names: its `url`, inside whichever kind of result it is (`healthFix.url`).
fn link_of(result: &Value) -> Option<String> {
    if let Some(u) = result["url"].as_str().filter(|u| !u.is_empty()) {
        return Some(u.to_string());
    }
    result.as_object()?.values().find_map(|v| v["url"].as_str().filter(|u| !u.is_empty()).map(str::to_string))
}

// ---------------------------------------------------------------- what a board keeps

/// What a row says while its fix goes on, or once it's over (UpkeepModel.FixProgress).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub words: String,
    pub running: bool,
    pub failed: bool,
}

impl Progress {
    pub fn doing(action: &str) -> Progress {
        Progress { words: doing(action).into(), running: true, failed: false }
    }

    pub fn failed(words: &str) -> Progress {
        Progress { words: words.into(), running: false, failed: true }
    }
}

/// What a board keeps of its fixes: each row's words by its key, and the sign-in pages waiting to open.
#[derive(Clone, Debug, Default)]
pub struct Fixes {
    pub progress: HashMap<String, Progress>,
    pub links: Vec<String>,
    pub checking: bool,
}

impl Fixes {
    /// The fixes asked for that aren't under way already, each saying what it's doing at once (UpkeepModel.start). One
    /// with nothing FixHealth takes isn't started: core would turn the lot down.
    pub fn start(&mut self, fixes: Vec<Fix>) -> Vec<Fix> {
        let mut todo: Vec<Fix> = vec![];
        for f in fixes {
            if !f.fixable() || self.progress.get(&f.key()).is_some_and(|p| p.running) || todo.iter().any(|t| t.key() == f.key()) {
                continue;
            }
            self.progress.insert(f.key(), Progress::doing(f.action()));
            todo.push(f);
        }
        todo
    }

    /// Core turned the lot down (all or none): each row says why.
    pub fn refused(&mut self, fixes: &[Fix], words: &str) {
        for f in fixes {
            self.progress.insert(f.key(), Progress::failed(words));
        }
    }

    /// Core made these jobs: each fix's first job is followed, `(job, row's key)`; a fix it made none for says so.
    pub fn made(&mut self, fixes: &[Fix], jobs: &[HealthJob]) -> Vec<(String, String)> {
        let mut followed: Vec<(String, String)> = vec![];
        for j in jobs {
            let Some(f) = row_for(j, fixes) else { continue };
            let k = f.key();
            if !followed.iter().any(|(_, x)| *x == k) {
                followed.push((j.job.clone(), k));
            }
        }
        for f in fixes {
            if !followed.iter().any(|(_, k)| *k == f.key()) {
                self.progress.insert(f.key(), Progress::failed(NO_JOB));
            }
        }
        followed
    }

    /// A followed job's answer, on its row (a sign-in's page to open); true: it's over.
    pub fn heard(&mut self, key: &str, now: &JobNow) -> bool {
        if let JobNow::Done { link: Some(l), .. } = now {
            self.links.push(l.clone());
        }
        match now.progress() {
            Some(p) => {
                let over = !p.running;
                self.progress.insert(key.to_string(), p);
                over
            }
            None => false,
        }
    }

    /// Still going after five minutes: the row stops waiting.
    pub fn gave_up(&mut self, key: &str) {
        self.progress.insert(key.to_string(), Progress { words: STILL_GOING.into(), running: false, failed: false });
    }

    /// The next sign-in page to open.
    pub fn take_link(&mut self) -> Option<String> {
        (!self.links.is_empty()).then(|| self.links.remove(0))
    }
}

// ---------------------------------------------------------------- the fixture's

/// A sign-in's page in the fixture (Linear's, on mac-m4): nowhere real, and never opened (a stills run would pop a
/// browser): its row says it instead (`fixture_would_open`)
pub const FIXTURE_SIGN_IN: &str = "https://example.com/pointman-fixture/sign-in";

/// What a fixture sign-in's row says once its job's done, in place of opening its page.
pub fn fixture_would_open(url: &str) -> String {
    format!("Would open {url} (the fixture opens nothing)")
}
/// The fixture's machine whose fixes fail: nixos (offline, so its node never answers)
pub const FIXTURE_FAILS_ON: &str = "nixos";

/// The fixture board's fixes (FixtureBoard's `fixes`): a fix's job takes `takes`, then it's done, except nixos's,
/// which fail with no words of their own (so the row says Swift's "It didn't work"), and a sign-in's, which says the
/// page it would open rather than handing one over (`take_fix_link` stays empty). `reports` after a job's done, its
/// machine reports its parts again with the part fixed (the row goes). Check now takes `takes` too. Tests set the times
/// (zero, or an hour); the app's fixture moves on its own, and `moves` says how far, for the board's `version()`.
#[derive(Debug)]
pub struct FixtureFixes {
    pub takes: Duration,
    pub reports: Duration,
    /// set: core turns the next fixes down with these words
    pub refuse: Option<String>,
    /// each fix FixHealth was asked for, in order: (machine, part, action)
    pub asked: Vec<(String, String, String)>,
    /// how many times Check now was asked
    pub checks: usize,
    jobs: Vec<(Fix, Instant)>,
    /// the rows core turned down
    kept: Fixes,
    checked: Option<Instant>,
}

impl Default for FixtureFixes {
    fn default() -> FixtureFixes {
        FixtureFixes {
            takes: Duration::from_secs(2),
            reports: Duration::from_secs(4),
            refuse: None,
            asked: vec![],
            checks: 0,
            jobs: vec![],
            kept: Fixes::default(),
            checked: None,
        }
    }
}

impl FixtureFixes {
    /// FixHealth on the fixture: the fixes not under way already, each a job from now (or, `refuse` set, each turned
    /// down with its words). One with nothing FixHealth takes isn't asked, as the live board's.
    pub fn ask(&mut self, fixes: Vec<Fix>) {
        let running: Vec<String> = self.progress().into_iter().filter(|(_, p)| p.running).map(|(k, _)| k).collect();
        let mut todo: Vec<Fix> = vec![];
        for f in fixes {
            if f.fixable() && !running.contains(&f.key()) && !todo.iter().any(|t| t.key() == f.key()) {
                todo.push(f);
            }
        }
        for f in &todo {
            self.asked.extend(f.actions.iter().filter(|a| FIXABLE.contains(&a.as_str())).map(|a| (f.machine.clone(), f.part.clone(), a.clone())));
        }
        if let Some(words) = self.refuse.clone() {
            self.kept.refused(&todo, &words);
            return;
        }
        let now = Instant::now();
        for f in todo {
            self.kept.progress.remove(&f.key());
            self.jobs.push((f, now));
        }
    }

    /// What a fix's job is now, as GetJob would say.
    fn job_now(&self, f: &Fix, at: Instant) -> JobNow {
        if at.elapsed() < self.takes {
            JobNow::Going(None)
        } else if f.machine == FIXTURE_FAILS_ON {
            JobNow::Failed(None)
        } else if f.action() == "auth" {
            JobNow::Done { words: Some(fixture_would_open(FIXTURE_SIGN_IN)), link: None }
        } else {
            JobNow::Done { words: None, link: None }
        }
    }

    /// Each row's words now: the refused ones, then each job's (a later job for a row over an earlier one).
    pub fn progress(&self) -> HashMap<String, Progress> {
        let mut out = self.kept.progress.clone();
        for (f, at) in &self.jobs {
            let p = self.job_now(f, *at).progress().unwrap_or_else(|| Progress::doing(f.action()));
            out.insert(f.key(), p);
        }
        out
    }

    /// Check now on the fixture: under way for `takes`.
    pub fn check(&mut self) {
        self.checks += 1;
        self.checked = Some(Instant::now());
    }

    pub fn checking(&self) -> bool {
        self.checked.is_some_and(|t| t.elapsed() < self.takes)
    }

    /// The machines' parts once each machine has reported again after its fixes: a part fixed needs nothing more, is
    /// OK, and runs its newest version.
    pub fn applied(&self, mut health: Vec<pb::Health>) -> Vec<pb::Health> {
        for (f, at) in &self.jobs {
            if at.elapsed() < self.takes + self.reports || f.machine == FIXTURE_FAILS_ON {
                continue;
            }
            for h in health.iter_mut().filter(|h| h.machine.as_option().is_some_and(|m| m.name == f.machine)) {
                for p in h.parts.iter_mut().filter(|p| p.id == f.part) {
                    p.needs.clear();
                    p.state = pb::health::part::State::STATE_OK.into();
                    if let Some(l) = p.latest.clone() {
                        p.version = Some(l);
                    }
                }
            }
        }
        health
    }

    /// How far the fixes have moved on their own: each job done, each machine reported again, each check over. The
    /// board's `version()` adds it, so the app reads it again as it moves.
    pub fn moves(&self) -> u64 {
        let mut n = 0u64;
        for (_, at) in &self.jobs {
            let e = at.elapsed();
            n += (e >= self.takes) as u64 + (e >= self.takes + self.reports) as u64;
        }
        n + self.checked.is_some_and(|t| t.elapsed() >= self.takes) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix(machine: &str, part: &str, actions: &[&str]) -> Fix {
        Fix { machine: machine.into(), part: part.into(), actions: actions.iter().map(|a| a.to_string()).collect() }
    }

    #[test]
    fn a_fix_is_named_by_its_sign_in_then_its_update_then_its_restart() {
        assert_eq!(fix("nixos", "node", &["restart", "update"]).action(), "update");
        assert_eq!(fix("m", "mcp/linear", &["update", "auth"]).action(), "auth");
        assert_eq!(fix("m", "x", &["check"]).action(), "check");
        assert_eq!(verb("credential", "auth"), "Add");
        assert_eq!((verb("harness", "update"), verb("mcp", "auth"), verb("node", "restart"), verb("node", "check")), ("Update".into(), "Sign in".into(), "Restart".into(), "Check".into()));
        assert_eq!((doing("update"), doing("auth"), doing("restart"), doing("check")), ("Updating…", "Getting the sign-in page…", "Restarting…", "Working…"));
        assert_eq!(fix_all(3), "Fix all 3");
    }

    #[test]
    fn a_sign_in_thats_someones_is_theirs_and_the_rest_is_owners_and_admins() {
        assert!(can_fix(&["auth"], Some("james"), "james", false));
        assert!(!can_fix(&["auth"], Some("james"), "airlane", true), "an owner can't sign in as someone else");
        assert!(can_fix(&["auth"], None, "airlane", true));
        assert!(!can_fix(&["update"], None, "james", false));
        assert!(can_fix(&["update", "restart"], None, "james", true));
        assert!(!can_fix::<&str>(&[], None, "james", true), "failing with nothing to do: no fix");
        assert!(!can_fix(&["check"], None, "james", true), "only a check: FixHealth takes none, so no button and not in Fix all");
        assert!(can_fix(&["update", "check"], None, "james", true), "an update beside a check: the update's fix");
    }

    #[test]
    fn fix_health_asks_for_each_thing_each_part_needs_that_core_takes() {
        let r = fix_request(&[fix("nixos", "node", &["update", "restart"]), fix("mac-m4", "mcp/linear", &["auth", "check"])]);
        assert_eq!(
            r,
            json!({"fixes": [
                {"machine": {"name": "nixos"}, "part": "node", "action": "ACTION_UPDATE"},
                {"machine": {"name": "nixos"}, "part": "node", "action": "ACTION_RESTART"},
                {"machine": {"name": "mac-m4"}, "part": "mcp/linear", "action": "ACTION_AUTH"},
            ]})
        );
    }

    #[test]
    fn a_job_finds_its_row_by_machine_and_part_then_part_then_the_only_one() {
        let fixes = [fix("mac-m4", "harness/claude", &["update"]), fix("nixos", "node", &["update"])];
        let job = |machine: &str, part: Option<&str>| HealthJob { job: "job_1".into(), machine: machine.into(), part: part.map(str::to_string) };
        assert_eq!(row_for(&job("nixos", Some("node")), &fixes).map(|f| f.machine.as_str()), Some("nixos"));
        assert_eq!(row_for(&job("node_7", Some("harness/claude")), &fixes).map(|f| f.machine.as_str()), Some("mac-m4"), "the machine named by its node");
        assert_eq!(row_for(&job("nixos", None), &fixes), None, "two asked: no guess");
        assert_eq!(row_for(&job("nixos", None), &fixes[1..]).map(|f| f.part.as_str()), Some("node"));
        let jobs = jobs_of(&json!({"jobs": [
            {"job": {"id": "job_1"}, "machine": {"id": "machine_1", "name": "mac-m4"}, "part": "harness/claude", "action": "ACTION_UPDATE"},
            {"job": {"id": "job_2"}, "machine": {"id": "machine_3"}, "part": "node"},
            {"machine": {"name": "nixos"}, "part": "node"},
        ]}));
        assert_eq!(jobs.len(), 2, "one without a job is no job");
        assert_eq!((jobs[1].machine.as_str(), jobs[1].part.as_deref()), ("machine_3", Some("node")));
    }

    #[test]
    fn a_jobs_answer_says_on_its_row_what_swift_says() {
        let now = |v: Value| JobNow::of(&v);
        assert_eq!(now(json!({"state": "STATE_RUNNING"})).progress(), None, "no words of its own: the row keeps Updating…");
        assert_eq!(now(json!({"state": "STATE_RUNNING", "message": "Installing 2.4.3"})).progress().unwrap().words, "Installing 2.4.3");
        assert_eq!(now(json!({"state": "STATE_DONE"})).progress(), Some(Progress { words: "Done".into(), running: false, failed: false }));
        assert_eq!(now(json!({"state": "STATE_DONE", "message": "run /mcp in Claude Code"})).progress().unwrap().words, "run /mcp in Claude Code");
        let signed = now(json!({"state": "STATE_DONE", "result": {"healthFix": {"url": "https://linear.app/oauth"}}}));
        assert_eq!(signed, JobNow::Done { words: None, link: Some("https://linear.app/oauth".into()) });
        assert_eq!(signed.progress().unwrap().words, "Finish signing in, in the page that opened");
        assert_eq!(now(json!({"state": "STATE_FAILED"})).progress(), Some(Progress::failed("It didn't work")));
        assert_eq!(now(json!({"state": "STATE_CANCELLED", "message": "the node stopped"})).progress(), Some(Progress::failed("the node stopped")));
    }

    #[test]
    fn a_fix_under_way_isnt_asked_again_and_one_core_made_no_job_for_says_so() {
        let mut f = Fixes::default();
        let asked = vec![fix("mac-m4", "harness/claude", &["update"]), fix("nixos", "node", &["update", "restart"])];
        assert_eq!(f.start(asked.clone()).len(), 2);
        assert_eq!(f.progress["nixos/node"], Progress::doing("update"));
        assert!(f.start(asked.clone()).is_empty(), "both under way");
        assert!(f.start(vec![fix("mac-m4", "extension/rota", &["check"])]).is_empty(), "only a check: nothing core takes");
        assert!(!f.progress.contains_key("mac-m4/extension/rota"), "and its row says nothing");
        let followed = f.made(&asked, &[HealthJob { job: "job_9".into(), machine: "mac-m4".into(), part: Some("harness/claude".into()) }]);
        assert_eq!(followed, [("job_9".to_string(), "mac-m4/harness/claude".to_string())]);
        assert_eq!(f.progress["nixos/node"], Progress::failed(NO_JOB));
        assert!(!f.heard("mac-m4/harness/claude", &JobNow::Going(None)));
        assert!(f.heard("mac-m4/harness/claude", &JobNow::Done { words: None, link: Some("https://x".into()) }));
        assert_eq!(f.take_link().as_deref(), Some("https://x"));
        assert_eq!(f.take_link(), None, "once");
        f.gave_up("nixos/node");
        assert_eq!(f.progress["nixos/node"].words, "Still going: check back soon");
        f.refused(&asked, "Only owners and admins update machines");
        assert!(f.progress.values().all(|p| p.failed && p.words == "Only owners and admins update machines"));
    }

    #[test]
    fn the_fixtures_jobs_go_updating_then_done_and_nixoss_fail() {
        let mut fx = FixtureFixes { takes: Duration::from_secs(3600), ..Default::default() };
        fx.ask(vec![fix("mac-m4", "harness/claude", &["update"]), fix("nixos", "node", &["update", "restart"])]);
        assert_eq!(fx.progress()["mac-m4/harness/claude"], Progress::doing("update"));
        assert_eq!(fx.asked.len(), 3);
        fx.ask(vec![fix("mac-m4", "harness/claude", &["update"])]);
        assert_eq!(fx.asked.len(), 3, "under way: not asked again");
        assert_eq!(fx.moves(), 0);
        fx.takes = Duration::ZERO;
        fx.reports = Duration::from_secs(3600);
        assert_eq!(fx.progress()["mac-m4/harness/claude"], Progress { words: "Done".into(), running: false, failed: false });
        assert_eq!(fx.progress()["nixos/node"], Progress::failed("It didn't work"));
        assert_eq!(fx.moves(), 2);
        // once it's reported again, the part's fixed
        let h: Vec<pb::Health> = crate::machines::MachinesFixture::default().health.unwrap();
        let claude = |h: &[pb::Health]| h[0].parts.iter().find(|p| p.id == "harness/claude").unwrap().clone();
        assert!(!claude(&fx.applied(h.clone())).needs.is_empty(), "not reported yet");
        fx.reports = Duration::ZERO;
        let after = fx.applied(h);
        assert!(claude(&after).needs.is_empty() && claude(&after).version.as_deref() == Some("2.4.3"));
        assert!(!after[2].parts[0].needs.is_empty(), "nixos's failed: still needs its update");
    }

    #[test]
    fn the_fixtures_sign_in_says_the_page_it_would_open_and_core_can_turn_fixes_down() {
        let mut fx = FixtureFixes { takes: Duration::ZERO, ..Default::default() };
        fx.ask(vec![fix("mac-m4", "mcp/linear", &["auth"]), fix("mac-m4", "extension/rota", &["check"])]);
        assert_eq!(
            fx.progress()["mac-m4/mcp/linear"],
            Progress { words: "Would open https://example.com/pointman-fixture/sign-in (the fixture opens nothing)".into(), running: false, failed: false }
        );
        assert_eq!(fx.asked, [("mac-m4".to_string(), "mcp/linear".to_string(), "auth".to_string())], "only a check: not asked");
        assert!(!fx.progress().contains_key("mac-m4/extension/rota"));
        fx.refuse = Some("Not yours to fix".into());
        fx.ask(vec![fix("mac-m4", "harness/claude", &["update"])]);
        assert_eq!(fx.progress()["mac-m4/harness/claude"], Progress::failed("Not yours to fix"));
        fx.check();
        assert!(!fx.checking(), "takes nothing here");
        assert_eq!(fx.checks, 1);
    }

    #[test]
    fn keep_awake_offers_a_node_update_only_to_whoever_may_do_it() {
        let h: Vec<pb::Health> = crate::machines::MachinesFixture::default().health.unwrap();
        let (f, line) = node_update(&h, "nixos", "james", true).unwrap();
        assert_eq!((f.key(), line), ("nixos/node".to_string(), "0.4.11 → 0.4.12, then a restart".to_string()));
        assert_eq!(update_node_title("nixos"), "Update nixos's node");
        assert!(node_update(&h, "nixos", "james", false).is_none(), "a member can't update it");
        assert!(node_update(&h, "mac-m4", "james", true).is_none(), "up to date");
        assert_eq!(runs_version("0.4.11"), "It runs v0.4.11.");
    }
}
