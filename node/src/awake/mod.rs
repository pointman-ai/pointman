//! Keeping this machine awake (MB-577, MB-781; docs/dev/keep-awake.md): a machine that sleeps strands its jobs. On
//! 21 Oct James's MacBook Air took spawn 9261 at 08:22 and only ran it at 08:53, once it woke.
//!
//! - **The setting:** node.toml's `[keep_awake]` (`~/.config/pointman/node.toml`, this machine's own settings;
//!   `pointman config set node.keep_awake.mode working`): its mode (off, the default; working; always; schedule),
//!   a session over it, and the battery and display rules ([`decide`]). The old `keep_awake = true` is refused
//!   with the words of its new form, `mode = "always"` (MB-781's one-time move went in MB-790).
//! - **On a Mac:** a power assertion that keeps the Mac from sleeping while it's idle (`PreventUserIdleSystemSleep`,
//!   as `caffeinate -i` does), and `PreventUserIdleDisplaySleep` too when `display` says so. The display still sleeps
//!   otherwise, and closing the lid still does (macOS's own rule: only root changes it, step 4). macOS lets go of a
//!   process's assertions when it exits, however it does.
//! - **On Linux:** a logind `sleep:idle` block inhibitor, held by a `systemd-inhibit` child that ends with the node.
//! - **Looked at every 2 s:** node.toml when its size or time changed, and every time the power source, the work
//!   here and the clock, so a change holds or lets go within 2 s. A session whose `until` has passed is taken out of
//!   the file.
//! - **Status:** [`KeepAwakeStatus`] (what it holds, why, what blocks it, who else holds the machine awake), in node
//!   health's part `node/awake` and the local API's `node.state`; with node.toml as NodeSettings and its version, in
//!   what the node says to core (its offer: [`Keeper::report`], nodesettings.rs, MB-782).

pub mod decide;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tracing::{info, warn};

use crate::health::common::Part;
use crate::nodetoml::Mode;
use crate::proto::SettingsReport;
use crate::types::pointman::v1::{keep_awake, KeepAwakeStatus, NodeSettings};

use decide::{Busy, Decision, Now, Settings};

/// This machine's own settings (nodetoml.rs): `node.*` on the command line.
pub use crate::nodetoml::path;
/// Its table in the file, and after `node.` on the command line.
pub const KEY: &str = "keep_awake";
/// Its node health part, under the machine's `node`.
pub const PART: &str = "node/awake";
/// How often the node looks for an edit.
pub const EVERY: Duration = Duration::from_secs(2);
/// How long who else holds the machine awake is kept before it's asked again.
const OTHERS_FOR: Duration = Duration::from_secs(30);
/// What the assertion or lock says it's for (`pmset -g assertions`, `systemd-inhibit --list`).
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
const REASON: &str =
    "Pointman's node: node.keep_awake says so, so this machine's jobs aren't left waiting while it sleeps";
/// The hint when `display` is on and the system has no lock for it.
const NO_DISPLAY_LOCK: &str =
    "display = true does nothing here: Linux has no display lock, so the desktop's own settings \
                               blank the screen";
/// What health and the log say on a machine whose node can't keep it awake.
const NOT_HERE: &str = "only a Mac's or a Linux machine's node keeps it awake: it does nothing here";

/// What keeps the machine awake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// From idle sleep.
    System,
    /// Its display too.
    Display,
}

/// The machine's own: what holds and lets go of it awake (IOKit on a Mac, logind on Linux), its power source, and
/// who else holds it awake. Tests give a fake, never a real one.
pub trait Power: Send + Sync {
    /// The name of what holds `kind` (`PreventUserIdleSystemSleep`, `sleep:idle`); None when this system has none.
    fn name(&self, kind: Kind) -> Option<&'static str>;
    /// Holds it: its id, or why the system refused.
    fn hold(&self, kind: Kind) -> Result<u64, String>;
    fn release(&self, id: u64);
    /// The power source now.
    fn source(&self) -> decide::Power {
        decide::Power::default()
    }
    /// Who else holds the machine awake now, by name.
    fn others(&self) -> Vec<String> {
        vec![]
    }
    /// What only an administrator can change.
    fn hint(&self) -> Option<String> {
        None
    }
}

/// This machine's: IOKit's on a Mac, logind's on Linux, none elsewhere.
pub fn power() -> Option<Arc<dyn Power>> {
    #[cfg(target_os = "macos")]
    return Some(Arc::new(mac::IoKit));
    #[cfg(target_os = "linux")]
    return Some(Arc::new(linux::Logind::default()));
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    None
}

/// The work going here now: agent runs, extension jobs, calls and open terminals (main.rs's, from the same counts
/// node health's `busy` gives). Its `ended` is the keeper's to fill.
pub type BusyFn = Arc<dyn Fn() -> Busy + Send + Sync>;

/// What runs after each look, with the keeper: the report to core (nodesettings::Reporter).
pub type AfterFn = Arc<dyn Fn(&Keeper) + Send + Sync>;

#[derive(Default)]
struct State {
    /// The file's size and time when last read; None before that, or with no file.
    seen: Option<(u64, SystemTime)>,
    read_once: bool,
    /// `[keep_awake]` as last read; None when node.toml can't be read.
    settings: Option<Settings>,
    /// Why node.toml can't be read.
    error: Option<String>,
    /// node.toml as last read, as NodeSettings (None when it can't be read), and its version (nodesettings.rs).
    reported: Option<NodeSettings>,
    version: String,
    /// Why the system refused to hold it.
    refused: Option<String>,
    /// What's held now: the machine's, and the display's.
    system: Option<u64>,
    display: Option<u64>,
    /// When the last work here ended, and whether some was going at the last look.
    ended: Option<i64>,
    was_busy: bool,
    /// The session last seen (its `until`, `by`, `why` and `awake`), and whether it began on battery under the line.
    session: Option<(String, bool)>,
    /// What it came to at the last look.
    decision: Option<Decision>,
    /// Who else holds the machine awake, and when that was asked.
    others: Option<(Instant, Vec<String>)>,
}

/// node.toml's `[keep_awake]`, followed: holds the machine awake while it says so.
pub struct Keeper {
    file: PathBuf,
    power: Option<Arc<dyn Power>>,
    busy: Mutex<Option<BusyFn>>,
    after: Mutex<Option<AfterFn>>,
    /// One look at a time: the 2 s loop's, or a job's ([`Keeper::look_now`]).
    looking: Mutex<()>,
    state: Mutex<State>,
}

impl Keeper {
    pub fn new(file: PathBuf, power: Option<Arc<dyn Power>>) -> Arc<Keeper> {
        Arc::new(Keeper {
            file,
            power,
            busy: Mutex::default(),
            after: Mutex::default(),
            looking: Mutex::default(),
            state: Mutex::default(),
        })
    }

    /// Where the work going here is counted, once the node has what counts it.
    pub fn set_busy(&self, busy: BusyFn) {
        *self.busy.lock().unwrap() = Some(busy);
    }

    /// What runs after each look: what the node says to core of its settings (nodesettings::Reporter).
    pub fn after_each_look(&self, after: AfterFn) {
        *self.after.lock().unwrap() = Some(after);
    }

    /// Looks now, then every [`EVERY`], off the runtime's threads.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let k = me.clone();
                let _ = tokio::task::spawn_blocking(move || k.look()).await;
                tokio::time::sleep(EVERY).await;
            }
        });
    }

    /// Reads node.toml when its size or time changed (or it came or went), then decides with the power source, the
    /// work here and the time, and holds or lets go to match. A file that can't be read lets go: off until it's
    /// fixed.
    pub fn look(&self) {
        self.look_at(Now::here());
    }

    /// Looks now, node.toml read again whatever its size and time say: after the node wrote it
    /// (nodesettings::update).
    pub fn look_now(&self) {
        self.state.lock().unwrap().read_once = false;
        self.look();
    }

    /// Runs `f` between two looks: none starts while it runs (the job that writes node.toml, nodesettings.rs).
    pub fn between_looks<R>(&self, f: impl FnOnce() -> R) -> R {
        let _one = self.looking.lock().unwrap_or_else(|e| e.into_inner());
        f()
    }

    fn look_at(&self, now: Now) {
        {
            let _one = self.looking.lock().unwrap_or_else(|e| e.into_inner());
            self.hold_at(now);
        }
        let after = self.after.lock().unwrap().clone();
        if let Some(after) = after {
            after(self);
        }
    }

    fn hold_at(&self, now: Now) {
        self.read();
        let mut busy = self.busy.lock().unwrap().as_ref().map(|f| f()).unwrap_or_default();
        let power = self.power.as_ref().map(|p| p.source()).unwrap_or_default();
        let decision = {
            let mut st = self.state.lock().unwrap();
            match (busy.going(), st.was_busy) {
                (true, _) => st.ended = None,
                (false, true) => st.ended = Some(now.unix),
                (false, false) => {}
            }
            st.was_busy = busy.going();
            busy.ended = st.ended;
            let Some(mut settings) = st.settings.clone() else {
                drop(st);
                return self.apply(None);
            };
            if let Some(s) = settings.session.as_mut() {
                // a session started on battery under the line was started there on purpose: it carries on
                let seen = format!("{:?} {:?} {:?} {}", s.until, s.by, s.why, s.awake);
                let under = power.battery && power.percent.is_some_and(|p| p < settings.stop_below_percent);
                let on_purpose = match &st.session {
                    Some((was, on_purpose)) if *was == seen => *on_purpose,
                    _ => under,
                };
                st.session = Some((seen, on_purpose));
                s.on_purpose = on_purpose;
            } else {
                st.session = None;
            }
            decide::decide(&settings, &power, &busy, &now)
        };
        if decision.session_over {
            match crate::nodetoml::put(&self.file, "keep_awake.session", None) {
                Ok(_) => info!("keep awake: the session in node.toml is over, so it's taken out"),
                Err(e) => warn!("keep awake: the session in node.toml is over, but taking it out failed: {e}"),
            }
        }
        self.apply(Some(decision));
    }

    /// node.toml again, when it changed.
    fn read(&self) {
        let stamp =
            std::fs::metadata(&self.file).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        {
            let mut st = self.state.lock().unwrap();
            if st.read_once && st.seen == stamp {
                return;
            }
            st.read_once = true;
            st.seen = stamp;
        }
        let (bytes, read) = crate::nodetoml::read_bytes(&self.file);
        let reported = read.as_ref().ok().map(crate::nodesettings::settings);
        let mut st = self.state.lock().unwrap();
        st.version = crate::nodesettings::version(&bytes);
        st.reported = reported;
        match read {
            Ok(t) => {
                st.settings = Some(Settings::from_toml(&t.keep_awake));
                st.error = None;
            }
            Err(e) => {
                if st.error.as_deref() != Some(e.as_str()) {
                    warn!("keep awake: {e}; off until that's fixed");
                }
                st.settings = None;
                st.error = Some(e);
            }
        }
    }

    /// Holds what the decision says (None: nothing), and lets go of the rest.
    fn apply(&self, d: Option<Decision>) {
        let mut st = self.state.lock().unwrap();
        let (system, display) = d.as_ref().map_or((false, false), |d| (d.hold, d.display));
        let Some(p) = self.power.clone() else {
            if system && st.decision.as_ref().is_none_or(|was| !was.hold) {
                info!("keep awake: {NOT_HERE}");
            }
            st.decision = d;
            return;
        };
        let mut refused = None;
        for (kind, want) in [(Kind::System, system), (Kind::Display, display && p.name(Kind::Display).is_some())] {
            let held = match kind {
                Kind::System => &mut st.system,
                Kind::Display => &mut st.display,
            };
            match (want, *held) {
                (true, None) => match p.hold(kind) {
                    Ok(id) => {
                        info!(
                            "keep awake: holding {} ({})",
                            p.name(kind).unwrap_or("it"),
                            d.as_ref().map_or("", |d| &d.why)
                        );
                        *held = Some(id);
                    }
                    Err(e) => refused = Some(e),
                },
                (false, Some(id)) => {
                    p.release(id);
                    info!("keep awake: let go of {}", p.name(kind).unwrap_or("it"));
                    *held = None;
                }
                _ => {}
            }
        }
        if refused.is_some() && refused != st.refused {
            warn!("keep awake: {}", refused.as_deref().unwrap_or_default());
        }
        st.refused = refused;
        st.decision = d;
    }

    /// Whether the machine is held awake now.
    #[cfg(test)]
    pub fn holding(&self) -> bool {
        self.state.lock().unwrap().system.is_some()
    }

    /// What it does now, as node health, `node.state` and (later) core show it.
    pub fn status(&self) -> KeepAwakeStatus {
        let others = self.others();
        let st = self.state.lock().unwrap();
        let mut s = KeepAwakeStatus::default();
        if let Some(e) = &st.error {
            s.mode = keep_awake::Mode::MODE_OFF.into();
            s.why = "node.toml can't be read".into();
            s.blocked = Some(e.clone());
        } else if let Some(d) = &st.decision {
            s.mode = mode(d.mode).into();
            s.why = d.why.clone();
            s.blocked = st
                .refused
                .clone()
                .or(d.blocked.clone())
                .or_else(|| (self.power.is_none() && d.hold).then(|| NOT_HERE.to_string()));
            s.until = d.until.map(timestamp).into();
        }
        s.holding = st.system.is_some();
        if let Some(p) = &self.power {
            let held = [(Kind::System, st.system), (Kind::Display, st.display)];
            s.assertions =
                held.iter().filter(|(_, id)| id.is_some()).filter_map(|(k, _)| p.name(*k)).map(String::from).collect();
            // `display` with nothing to hold it by (Linux) is said, not left quiet
            let display = st.settings.as_ref().is_some_and(|x| x.display) && p.name(Kind::Display).is_none();
            let hint: Vec<String> = p.hint().into_iter().chain(display.then(|| NO_DISPLAY_LOCK.to_string())).collect();
            s.hint = (!hint.is_empty()).then(|| hint.join("; "));
        }
        s.others = others;
        s
    }

    /// What the node says to core of its machine's settings, as of the last look: node.toml as NodeSettings, its
    /// version, and [`Keeper::status`].
    pub fn report(&self) -> SettingsReport {
        let awake = self.status();
        let st = self.state.lock().unwrap();
        SettingsReport { settings: st.reported.clone(), version: st.version.clone(), awake: Some(awake) }
    }

    /// Who else holds the machine awake: asked at most every [`OTHERS_FOR`].
    fn others(&self) -> Vec<String> {
        let Some(p) = &self.power else { return vec![] };
        if let Some((at, names)) = &self.state.lock().unwrap().others {
            if at.elapsed() < OTHERS_FOR {
                return names.clone();
            }
        }
        let names = p.others();
        self.state.lock().unwrap().others = Some((Instant::now(), names.clone()));
        names
    }

    /// Part `node/awake`: while the mode isn't off, a session runs, it holds, or node.toml is wrong; None otherwise.
    pub fn part(&self) -> Option<Part> {
        let machine = if cfg!(target_os = "macos") { "this Mac" } else { "this machine" };
        let (on, failing) = {
            let st = self.state.lock().unwrap();
            let on = st.error.is_some()
                || st.system.is_some()
                || st.decision.as_ref().is_some_and(|d| d.mode != Mode::Off || d.until.is_some())
                || st.settings.as_ref().is_some_and(|s| s.session.is_some());
            (on, st.error.is_some() || st.refused.is_some())
        };
        if !on {
            return None;
        }
        let s = self.status();
        let mode = mode_word(s.mode.to_i32());
        let why = match (&s.blocked, s.holding) {
            (Some(b), _) if failing => b.clone(),
            (_, true) => format!("keeps {machine} awake ({mode}): {}", s.why),
            (Some(b), false) => format!("doesn't keep {machine} awake ({mode}: {}): {b}", s.why),
            (None, false) => format!("lets {machine} sleep ({mode}): {}", s.why),
        };
        let mut p = Part::new(PART, "node").name("keep awake");
        p.parent = Some("node".into());
        Some(if failing { p.state("failing") } else { p }.why(Some(why)))
    }
}

/// KeepAwake.Mode for the file's mode.
fn mode(m: Mode) -> keep_awake::Mode {
    match m {
        Mode::Off => keep_awake::Mode::MODE_OFF,
        Mode::Working => keep_awake::Mode::MODE_WORKING,
        Mode::Always => keep_awake::Mode::MODE_ALWAYS,
        Mode::Schedule => keep_awake::Mode::MODE_SCHEDULE,
    }
}

/// A mode's word, as the file writes it.
fn mode_word(n: i32) -> &'static str {
    match n {
        2 => "working",
        3 => "always",
        4 => "schedule",
        _ => "off",
    }
}

fn timestamp(unix: i64) -> buffa_types::google::protobuf::Timestamp {
    buffa_types::google::protobuf::Timestamp { seconds: unix, ..Default::default() }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let Ok(st) = self.state.get_mut() else { return };
        for id in [st.system.take(), st.display.take()].into_iter().flatten() {
            if let Some(p) = &self.power {
                p.release(id);
            }
        }
    }
}

/// Sets one of node.toml's keep_awake keys (Some) or puts it back at its default (None), keeping the file's other
/// keys: the tests' way (the command line's is nodetoml.rs's `put`).
#[cfg(test)]
pub fn write(file: &std::path::Path, key: &str, value: Option<&str>) -> Result<(), String> {
    crate::nodetoml::put(file, &format!("{KEY}.{key}"), value).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Counts holds and releases, and refuses when told to: never a real assertion.
    #[derive(Default)]
    pub struct Fake {
        next: AtomicU64,
        pub held: Mutex<Vec<(Kind, u64)>>,
        pub released: Mutex<Vec<u64>>,
        pub refuse: Mutex<Option<String>>,
        pub source: Mutex<decide::Power>,
        /// As Linux: no lock for the display.
        pub no_display: bool,
    }

    impl Power for Fake {
        fn name(&self, kind: Kind) -> Option<&'static str> {
            match kind {
                Kind::System => Some("PreventUserIdleSystemSleep"),
                Kind::Display if self.no_display => None,
                Kind::Display => Some("PreventUserIdleDisplaySleep"),
            }
        }
        fn hold(&self, kind: Kind) -> Result<u64, String> {
            if let Some(e) = self.refuse.lock().unwrap().clone() {
                return Err(e);
            }
            let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
            self.held.lock().unwrap().push((kind, id));
            Ok(id)
        }
        fn release(&self, id: u64) {
            self.released.lock().unwrap().push(id);
        }
        fn source(&self) -> decide::Power {
            *self.source.lock().unwrap()
        }
        fn others(&self) -> Vec<String> {
            vec!["caffeinate: caffeinate command-line tool".into()]
        }
        fn hint(&self) -> Option<String> {
            Some("a closed lid".into())
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-awake-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(crate::nodetoml::FILE)
    }

    /// The file written again with another size, so a look within the same second still sees the edit.
    fn edit(file: &std::path::Path, key: &str, v: Option<&str>, pad: usize) {
        write(file, key, v).unwrap();
        let mut text = std::fs::read_to_string(file).unwrap();
        text.push_str(&"\n".repeat(pad));
        std::fs::write(file, text).unwrap();
    }

    /// Sunday 1 Nov 2026, 04:00 UTC.
    const T: i64 = 1_793_505_600;
    fn at(unix: i64) -> Now {
        Now { unix, offset: 0 }
    }

    #[test]
    fn each_mode_holds_and_lets_go() {
        let f = scratch("modes");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        k.look_at(at(T));
        assert!(!k.holding() && k.part().is_none(), "no file: off, nothing held, no part");

        edit(&f, "mode", Some("always"), 0);
        k.look_at(at(T));
        assert!(k.holding());
        assert_eq!(*fake.held.lock().unwrap(), [(Kind::System, 1)]);
        let p = k.part().unwrap().value();
        assert_eq!(
            (p["id"].as_str(), p["parent"].as_str(), p["state"].as_str()),
            (Some(PART), Some("node"), Some("ok"))
        );
        assert_eq!(
            p["why"],
            if cfg!(target_os = "macos") {
                "keeps this Mac awake (always): always"
            } else {
                "keeps this machine awake (always): always"
            }
        );
        k.look_at(at(T + 2));
        assert_eq!(fake.held.lock().unwrap().len(), 1, "unchanged: held once");

        edit(&f, "display", Some("true"), 1);
        k.look_at(at(T + 4));
        assert_eq!(*fake.held.lock().unwrap(), [(Kind::System, 1), (Kind::Display, 2)], "the display too");
        let s = k.status();
        assert_eq!(s.assertions, ["PreventUserIdleSystemSleep", "PreventUserIdleDisplaySleep"]);
        assert_eq!((s.others.len(), s.hint.as_deref()), (1, Some("a closed lid")));

        edit(&f, "mode", Some("off"), 2);
        k.look_at(at(T + 6));
        assert!(!k.holding() && k.part().is_none());
        assert_eq!(*fake.released.lock().unwrap(), [1, 2], "both let go");

        // working: while there's work, and linger after
        edit(&f, "mode", Some("working"), 3);
        let work = Arc::new(Mutex::new(Busy::default()));
        let w = work.clone();
        k.set_busy(Arc::new(move || w.lock().unwrap().clone()));
        k.look_at(at(T + 8));
        assert!(!k.holding(), "no work here");
        assert_eq!(
            k.part().unwrap().value()["why"].as_str().unwrap().split_once(" (").unwrap().1,
            "working): no work here"
        );
        work.lock().unwrap().runs = 2;
        k.look_at(at(T + 10));
        assert!(k.holding());
        assert_eq!(k.status().why, "2 agent runs");
        work.lock().unwrap().runs = 0;
        k.look_at(at(T + 12));
        assert!(k.holding(), "lingers");
        assert_eq!(k.status().why, "10 min after the last work here, until 04:10");
        assert_eq!(k.status().until.as_option().map(|t| t.seconds), Some(T + 612));
        k.look_at(at(T + 612));
        assert!(!k.holding(), "linger over");

        edit(&f, "mode", Some("always"), 4);
        k.look_at(at(T + 614));
        assert!(k.holding());
        std::fs::remove_file(&f).unwrap();
        k.look_at(at(T + 616));
        assert!(!k.holding(), "the file gone: off");
        edit(&f, "mode", Some("always"), 5);
        k.look_at(at(T + 618));
        let held = fake.held.lock().unwrap().len() as u64;
        drop(k);
        assert_eq!(fake.released.lock().unwrap().last(), Some(&held), "let go when the node stops");
    }

    #[test]
    fn battery_rules_and_a_session_on_purpose() {
        let f = scratch("battery");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        edit(&f, "mode", Some("always"), 0);
        *fake.source.lock().unwrap() = decide::Power { battery: true, percent: Some(15), low_power: false };
        k.look_at(at(T));
        assert!(!k.holding());
        let s = k.status();
        assert_eq!((s.blocked.as_deref(), s.holding), (Some("on battery"), false));
        assert!(k.part().unwrap().value()["why"].as_str().unwrap().ends_with("(always: always): on battery"));

        edit(&f, "on_battery", Some("true"), 1);
        k.look_at(at(T + 2));
        assert_eq!(k.status().blocked.as_deref(), Some("battery at 15%"));
        // a session started under the line carries on under it
        edit(&f, "session.awake", Some("true"), 2);
        k.look_at(at(T + 4));
        assert!(k.holding(), "{:?}", k.status());
        *fake.source.lock().unwrap() = decide::Power { battery: true, percent: Some(12), low_power: false };
        k.look_at(at(T + 6));
        assert!(k.holding(), "still the one it started under");
        // one started above it stops there
        edit(&f, "session", None, 3);
        *fake.source.lock().unwrap() = decide::Power { battery: true, percent: Some(60), low_power: false };
        k.look_at(at(T + 7));
        edit(&f, "session.awake", Some("true"), 4);
        k.look_at(at(T + 8));
        assert!(k.holding());
        *fake.source.lock().unwrap() = decide::Power { battery: true, percent: Some(19), low_power: false };
        k.look_at(at(T + 10));
        assert_eq!((k.holding(), k.status().blocked.as_deref()), (false, Some("battery at 19%")));
        // with on_battery off, a mode doesn't hold on battery, but a session does
        edit(&f, "on_battery", None, 5);
        *fake.source.lock().unwrap() = decide::Power { battery: true, percent: Some(60), low_power: false };
        k.look_at(at(T + 12));
        assert!(k.holding(), "a session holds on battery: {:?}", k.status());
        edit(&f, "session", None, 6);
        k.look_at(at(T + 14));
        assert_eq!((k.holding(), k.status().blocked.as_deref()), (false, Some("on battery")), "the mode doesn't");
    }

    #[test]
    fn a_session_that_ends_is_taken_out_of_the_file() {
        let f = scratch("session");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        edit(&f, "mode", Some("working"), 0);
        edit(&f, "session.awake", Some("true"), 1);
        edit(&f, "session.until", Some("2026-11-01T05:00:00Z"), 2);
        edit(&f, "session.by", Some("james"), 3);
        k.look_at(at(T));
        assert!(k.holding());
        assert_eq!(k.status().why, "until 05:00 (@james)");
        assert_eq!(k.status().mode.to_i32(), keep_awake::Mode::MODE_ALWAYS as i32);
        k.look_at(at(T + 3600));
        assert!(!k.holding(), "over: working mode again, with no work");
        let t = crate::nodetoml::read(&f).unwrap();
        assert_eq!((t.keep_awake.session, t.keep_awake.mode), (None, Some(Mode::Working)), "taken out, the rest kept");
    }

    #[test]
    fn a_wrong_file_or_a_refusal_is_said_in_health() {
        let f = scratch("wrong");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        edit(&f, "mode", Some("always"), 0);
        k.look_at(at(T));
        std::fs::write(&f, "keep_awake = 1\n").unwrap();
        k.look_at(at(T + 2));
        assert!(!k.holding(), "a file that can't be read lets go");
        let p = k.part().unwrap().value();
        assert_eq!(p["state"], "failing");
        assert!(p["why"].as_str().unwrap().contains("node.toml"), "{p}");
        std::fs::write(&f, "keep_awake = true\n").unwrap();
        k.look_at(at(T + 4));
        assert!(k.part().unwrap().value()["why"].as_str().unwrap().contains("the old form"), "the old bool, refused");

        *fake.refuse.lock().unwrap() = Some("macOS refused the power assertion (IOReturn 0xe00002c2)".into());
        std::fs::write(&f, "").unwrap();
        edit(&f, "mode", Some("always"), 6);
        k.look_at(at(T + 6));
        assert!(!k.holding());
        let p = k.part().unwrap().value();
        assert_eq!(
            (p["state"].as_str(), p["why"].as_str()),
            (Some("failing"), Some("macOS refused the power assertion (IOReturn 0xe00002c2)"))
        );
    }

    #[test]
    fn a_machine_with_no_way_to_does_nothing_and_says_so() {
        let f = scratch("elsewhere");
        let k = Keeper::new(f.clone(), None);
        edit(&f, "mode", Some("always"), 0);
        k.look_at(at(T));
        assert!(!k.holding());
        let s = k.status();
        assert_eq!((s.holding, s.blocked.as_deref()), (false, Some(NOT_HERE)));
        edit(&f, "mode", Some("off"), 1);
        k.look_at(at(T + 2));
        assert!(k.part().is_none());
    }

    /// `display = true` where nothing holds the display (Linux) is said in the hint, and only the machine is held.
    #[test]
    fn a_display_with_no_lock_for_it_says_so() {
        let f = scratch("nodisplay");
        let fake = Arc::new(Fake { no_display: true, ..Default::default() });
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        edit(&f, "mode", Some("always"), 0);
        k.look_at(at(T));
        assert_eq!(k.status().hint.as_deref(), Some("a closed lid"), "display off: the system's hint alone");
        edit(&f, "display", Some("true"), 1);
        k.look_at(at(T + 2));
        let s = k.status();
        assert_eq!(s.assertions, ["PreventUserIdleSystemSleep"], "the machine, not the display");
        assert_eq!(s.hint, Some(format!("a closed lid; {NO_DISPLAY_LOCK}")));
    }

    /// node.state's `awake`: the status as proto JSON.
    #[test]
    fn the_status_is_keep_awake_status_s_json() {
        let f = scratch("json");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        edit(&f, "mode", Some("always"), 0);
        k.look_at(at(T));
        let v = serde_json::to_value(k.status()).unwrap();
        assert_eq!(v["holding"], true);
        assert_eq!(v["mode"], "MODE_ALWAYS");
        assert_eq!(v["why"], "always");
        assert_eq!(v["assertions"], serde_json::json!(["PreventUserIdleSystemSleep"]));
    }
}

/// On this machine's own power, not a fake (Mac: IOKit; Linux: logind): they hold and let go for real, so they're
/// left out of the usual run. `cargo test --bin pointman -- awake::real --ignored --test-threads=1 --nocapture`.
#[cfg(test)]
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod real {
    use super::*;
    use std::time::Instant;

    /// What the system lists as holding it awake: `pmset -g assertions`, or `systemd-inhibit --list`.
    fn listed() -> String {
        let out = if cfg!(target_os = "macos") {
            std::process::Command::new("pmset").args(["-g", "assertions"]).output()
        } else {
            std::process::Command::new("systemd-inhibit").args(["--list", "--no-pager"]).output()
        };
        String::from_utf8_lossy(&out.expect("the system lists what holds it awake").stdout).into_owned()
    }

    /// Whether process `pid`'s hold of `what` is listed: on a Mac by its pid, on Linux by its WHO (the lock is its
    /// systemd-inhibit child's).
    fn held(pid: u32, what: &str) -> bool {
        let list = listed();
        if cfg!(target_os = "macos") {
            list.lines().any(|l| l.contains(&format!("pid {pid}(")) && l.contains(what))
        } else {
            list.lines().any(|l| l.contains("Pointman") && l.contains("sleep:idle"))
        }
    }

    fn wait_for(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "{what}, after 20 s:\n{}", listed());
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-awake-real-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(crate::nodetoml::FILE)
    }

    /// Each mode set as `pointman config set node.keep_awake.*` sets it (nodetoml::put), and what the system lists
    /// before and after.
    #[test]
    #[ignore]
    fn each_mode_holds_and_lets_go_for_real() {
        let f = scratch("modes");
        let me = std::process::id();
        let system = if cfg!(target_os = "macos") { "PreventUserIdleSystemSleep" } else { "sleep:idle" };
        let k = Keeper::new(f.clone(), power());
        let work = Arc::new(Mutex::new(Busy::default()));
        let w = work.clone();
        k.set_busy(Arc::new(move || w.lock().unwrap().clone()));
        let set = |key: &str, v: Option<&str>| {
            crate::nodetoml::put(&f, &format!("keep_awake.{key}"), v).unwrap();
            k.look();
            eprintln!("{key} = {v:?}: {}", serde_json::to_string(&k.status()).unwrap());
        };
        k.look();
        assert!(!held(me, system), "before: nothing of ours\n{}", listed());
        set("on_battery", Some("true")); // so a laptop off its charger still shows each mode
        set("mode", Some("always"));
        wait_for("always: held", || held(me, system));
        if cfg!(target_os = "macos") {
            set("display", Some("true"));
            wait_for("display: held", || held(me, "PreventUserIdleDisplaySleep"));
            set("display", None);
            wait_for("display: let go", || !held(me, "PreventUserIdleDisplaySleep"));
        }
        set("mode", Some("off"));
        wait_for("off: let go", || !held(me, system));
        set("linger", Some("0"));
        set("mode", Some("working"));
        assert!(!held(me, system), "working with no work: nothing\n{}", listed());
        work.lock().unwrap().runs = 1;
        k.look();
        wait_for("working, a run: held", || held(me, system));
        work.lock().unwrap().runs = 0;
        k.look();
        wait_for("working, the run over: let go", || !held(me, system));
        set(
            "windows",
            Some(r#"[{ days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"], from = "00:00", to = "24:00" }]"#),
        );
        set("mode", Some("schedule"));
        wait_for("schedule, inside its window: held", || held(me, system));
        set("windows", None);
        set("mode", Some("schedule"));
        wait_for("schedule, no windows: let go", || !held(me, system));
        set("session.awake", Some("true"));
        wait_for("a session: held", || held(me, system));
        set("session", None);
        wait_for("the session gone: let go", || !held(me, system));
        eprintln!("others: {:?}", k.status().others);
    }

    /// The holder for the kill test: holds as a node with `mode = "always"` would, until it's killed.
    #[test]
    #[ignore]
    fn holder() {
        let Some(file) = std::env::var_os("PM_AWAKE_HOLDER") else { return };
        let k = Keeper::new(PathBuf::from(file), power());
        k.look();
        eprintln!("holding: {}", serde_json::to_string(&k.status()).unwrap());
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    /// A node killed with SIGKILL leaves nothing held: macOS drops a dead process's assertions, and on Linux the
    /// lock's systemd-inhibit child sees its pipe close.
    #[test]
    #[ignore]
    fn a_killed_node_leaves_nothing_held() {
        let f = scratch("kill");
        crate::nodetoml::put(&f, "keep_awake.mode", Some("always")).unwrap();
        crate::nodetoml::put(&f, "keep_awake.on_battery", Some("true")).unwrap();
        let system = if cfg!(target_os = "macos") { "PreventUserIdleSystemSleep" } else { "sleep:idle" };
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["awake::real::holder", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env("PM_AWAKE_HOLDER", &f)
            .spawn()
            .unwrap();
        let pid = child.id();
        wait_for("the holder holds", || held(pid, system));
        child.kill().unwrap(); // SIGKILL
        child.wait().unwrap();
        wait_for("killed: let go", || !held(pid, system));
        eprintln!("killed {pid}: nothing of its held");
    }
}
