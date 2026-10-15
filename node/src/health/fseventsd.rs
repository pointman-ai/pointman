//! fseventsd, the macOS service that tells apps a file changed, watched (James, thread 1018 [10999]): on 15 Oct
//! mac-m4's had grown to 13 GB and 140% CPU after 16 days up and had stopped passing changes on, so the dailies
//! extension saw no new files until it was restarted.
//!
//! - **A reading every 10 minutes:** its resident memory and CPU, from `ps -o rss=,%cpu= -p <pid>` with the pid
//!   from `pgrep -x fseventsd`. It runs as root, so libproc tells this user nothing of it; `ps` is setuid and
//!   can. Each reading is logged, so a steady climb (something that stopped reading its events) can be told
//!   from churn (rising and falling with builds).
//! - **A Needs you record,** `health/fseventsd`, while it's over 2 GB: what's wrong, and the fix (`sudo killall
//!   fseventsd`: launchd starts it again). Core makes it the machine's person's. It clears once it's back under
//!   1.5 GB, so a reading near the line doesn't flap. Its title names the memory in whole GB only, so the card
//!   changes (and comes back to the top) as it grows by a GB, not at every reading.
//! - **Node health:** part `fseventsd`, `failing` while the record is up.
//! - The node never restarts it itself: that needs root.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tracing::{info, warn};

use super::common::{Part, Runner, System};
use crate::needlink::{clean, NeedRecord, NeedSink};

/// How often it's read.
pub const EVERY: Duration = Duration::from_secs(600);
const GB: u64 = 1024 * 1024;
/// Over this (KiB, as `ps` counts), its record is raised…
pub const RAISE_KB: u64 = 2 * GB;
/// …and under this, cleared.
pub const CLEAR_KB: u64 = 3 * GB / 2;
/// Its record, under the machine.
pub const KEY: &str = "health/fseventsd";
pub const PART: &str = "fseventsd";
/// The longest pgrep or ps may take.
const RUN_FOR: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub pid: i32,
    /// Resident memory, in KiB.
    pub kb: u64,
    /// `ps`'s %CPU: past 100 on more than one core.
    pub cpu: f64,
}

/// A reading, or why there's none.
pub type Read = Result<Reading, String>;

pub struct Watch {
    machine: String,
    sink: Arc<dyn NeedSink>,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    last: Option<Read>,
    /// Whether its record is up.
    raised: bool,
}

/// Memory as people read it: MB under a GB, else GB to a tenth.
fn size(kb: u64) -> String {
    if kb < GB {
        format!("{} MB", (kb + 512) / 1024)
    } else {
        format!("{:.1} GB", kb as f64 / GB as f64)
    }
}

/// `ps -o rss=,%cpu=`'s line: KiB and percent (a comma for the point in some locales).
fn parse(out: &str) -> Option<(u64, f64)> {
    let mut words = out.split_whitespace();
    let kb = words.next()?.parse().ok()?;
    let cpu = words.next()?.replace(',', ".").parse().ok()?;
    Some((kb, cpu))
}

/// fseventsd's memory and CPU now.
pub fn read(runner: &dyn Runner) -> Read {
    let argv = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let pg =
        runner.run(&argv(&["/usr/bin/pgrep", "-x", "fseventsd"]), None, RUN_FOR).map_err(|e| format!("pgrep: {e}"))?;
    let pid = pg
        .stdout
        .split_whitespace()
        .next()
        .and_then(|p| p.parse::<i32>().ok())
        .filter(|p| *p > 0)
        .ok_or("it isn't running")?;
    let ps = runner
        .run(&argv(&["/bin/ps", "-o", "rss=,%cpu=", "-p", &pid.to_string()]), None, RUN_FOR)
        .map_err(|e| format!("ps: {e}"))?;
    let (kb, cpu) = parse(&ps.stdout).ok_or_else(|| format!("ps -p {pid} said {:?}", ps.tail(200)))?;
    Ok(Reading { pid, kb, cpu })
}

impl Watch {
    pub fn new(machine: String, sink: Arc<dyn NeedSink>) -> Arc<Watch> {
        Arc::new(Watch { machine, sink, seen: Mutex::default() })
    }

    /// Reads it now, then every [`EVERY`], off the runtime's threads.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let r = tokio::task::spawn_blocking(|| read(&System)).await.unwrap_or_else(|e| Err(e.to_string()));
                me.take(r);
                tokio::time::sleep(EVERY).await;
            }
        });
    }

    /// A reading, logged: over [`RAISE_KB`] the record is raised (its memory kept current), under [`CLEAR_KB`]
    /// it's cleared, and between the two it stays as it was. No reading changes nothing either.
    pub fn take(&self, r: Read) {
        let mut seen = self.seen.lock().unwrap();
        match &r {
            Ok(x) => {
                info!("fseventsd: {}, {:.0}% CPU (pid {})", size(x.kb), x.cpu, x.pid);
                if x.kb > RAISE_KB {
                    if !seen.raised {
                        info!("fseventsd: over {}: a Needs you record for {}'s person", size(RAISE_KB), self.machine);
                    }
                    seen.raised = true;
                    self.sink.set(self.record(x.kb));
                } else if x.kb < CLEAR_KB && seen.raised {
                    info!("fseventsd: back under {}: its record is cleared", size(CLEAR_KB));
                    seen.raised = false;
                    self.sink.clear(KEY);
                }
            }
            // said once, not at every reading
            Err(e) if !matches!(&seen.last, Some(Err(was)) if was == e) => warn!("fseventsd: no reading: {e}"),
            Err(_) => {}
        }
        seen.last = Some(r);
    }

    fn record(&self, kb: u64) -> NeedRecord {
        let gb = (kb + GB / 2) / GB;
        let m = &self.machine;
        NeedRecord {
            key: KEY.into(),
            state: "blocked",
            kind: Some("setup".into()),
            app: Some("fseventsd".into()),
            title: clean(
                &format!("fseventsd is at {gb} GB: apps that watch files (dailies, Xcode, Spotlight) miss changes"),
                192,
            ),
            msg: Some(clean(
                &format!(
                    "fseventsd, the macOS service that tells apps a file changed, is using {gb} GB of memory on {m}, \
                     and at that size it stops passing changes on. The fix: `sudo killall fseventsd` in a terminal on \
                     {m}. It's safe: launchd starts it again at once. This clears itself once it's back under 1.5 GB."
                ),
                2048,
            )),
        }
    }

    /// Part `fseventsd`: failing, with its memory, while its record is up; None before the first reading.
    pub fn part(&self) -> Option<Part> {
        let seen = self.seen.lock().unwrap();
        let p = Part::new(PART, "service").name("fseventsd");
        Some(match seen.last.as_ref()? {
            Ok(x) if seen.raised => p.state("failing").why(Some(format!(
                "{}, {:.0}% CPU: apps that watch files miss changes; `sudo killall fseventsd` on {} fixes it",
                size(x.kb),
                x.cpu,
                self.machine
            ))),
            Ok(x) => p.why(Some(format!("{}, {:.0}% CPU", size(x.kb), x.cpu))),
            Err(e) => p.state("unknown").why(Some(format!("no reading: {e}"))),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::common::Fake;

    /// What the watch asked of the registry: (key, the record) for a set, (prefix, None) for a clear.
    #[derive(Default)]
    struct Calls(Mutex<Vec<(String, Option<NeedRecord>)>>);

    impl NeedSink for Calls {
        fn set(&self, need: NeedRecord) {
            self.0.lock().unwrap().push((need.key.clone(), Some(need)));
        }
        fn clear(&self, prefix: &str) {
            self.0.lock().unwrap().push((prefix.into(), None));
        }
    }

    impl Calls {
        fn take(&self) -> Vec<(String, Option<NeedRecord>)> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    fn at(gb: f64, cpu: f64) -> Read {
        Ok(Reading { pid: 41831, kb: (gb * GB as f64) as u64, cpu })
    }

    #[test]
    fn over_2_gb_raises_the_record_under_1_5_clears_it_and_between_changes_nothing() {
        let calls = Arc::new(Calls::default());
        let w = Watch::new("mac-m4".into(), calls.clone());
        // between, and at the line, with nothing raised: nothing
        for gb in [0.01, 1.8, 2.0] {
            w.take(at(gb, 3.0));
        }
        assert!(calls.take().is_empty());
        // over: raised, for the setup it needs
        w.take(at(13.2, 140.0));
        let got = calls.take();
        assert_eq!(got.len(), 1);
        let need = got[0].1.clone().unwrap();
        assert_eq!(
            (need.key.as_str(), need.state, need.kind.as_deref(), need.app.as_deref()),
            (KEY, "blocked", Some("setup"), Some("fseventsd"))
        );
        assert_eq!(need.title, "fseventsd is at 13 GB: apps that watch files (dailies, Xcode, Spotlight) miss changes");
        let msg = need.msg.unwrap();
        assert!(msg.contains("`sudo killall fseventsd`") && msg.contains("launchd starts it again"), "{msg}");
        assert!(msg.contains("on mac-m4") && crate::needlink::valid_key(KEY));
        // still over: kept current, in whole GB
        w.take(at(14.4, 120.0));
        assert_eq!(calls.take()[0].1.as_ref().unwrap().title.split(':').next(), Some("fseventsd is at 14 GB"));
        // between, raised: it stays up as it was, and so does a failed reading
        w.take(at(1.9, 10.0));
        w.take(at(1.5, 10.0));
        w.take(Err("it isn't running".into()));
        assert!(calls.take().is_empty());
        // under: cleared, once
        w.take(at(1.4, 2.0));
        w.take(at(0.01, 2.0));
        assert_eq!(calls.take(), [(KEY.to_string(), None)]);
        // between again, cleared: nothing
        w.take(at(1.9, 2.0));
        assert!(calls.take().is_empty());
    }

    #[test]
    fn its_health_part_fails_while_the_record_is_up() {
        let w = Watch::new("mac-m4".into(), Arc::new(Calls::default()));
        assert_eq!(w.part(), None, "no part before the first reading");
        w.take(at(0.011, 44.5));
        let ok = w.part().unwrap();
        assert_eq!((ok.id.as_str(), ok.kind.as_str(), ok.state.as_str()), ("fseventsd", "service", "ok"));
        assert_eq!(ok.why.as_deref(), Some("11 MB, 44% CPU"));
        w.take(at(13.2, 140.0));
        let failing = w.part().unwrap();
        assert_eq!(failing.state, "failing");
        assert!(failing.needs.is_empty(), "the node can't run the fix: it needs root");
        assert_eq!(
            failing.why.as_deref(),
            Some("13.2 GB, 140% CPU: apps that watch files miss changes; `sudo killall fseventsd` on mac-m4 fixes it")
        );
        // between: still failing, as the record is still up
        w.take(at(1.8, 5.0));
        assert_eq!(w.part().unwrap().state, "failing");
        w.take(at(1.2, 5.0));
        assert_eq!(w.part().unwrap().state, "ok");
        w.take(Err("pgrep: it didn't finish in time".into()));
        let unknown = w.part().unwrap();
        assert_eq!(
            (unknown.state.as_str(), unknown.why.as_deref()),
            ("unknown", Some("no reading: pgrep: it didn't finish in time"))
        );
    }

    #[test]
    fn a_reading_from_pgrep_and_ps() {
        // as mac-m4's printed them on 15 Oct, minutes after a restart
        let r = Fake::new(&[("pgrep -x fseventsd", 0, "41831\n"), ("ps -o rss=,%cpu= -p 41831", 0, " 11808  44.5\n")]);
        assert_eq!(read(&r), Ok(Reading { pid: 41831, kb: 11808, cpu: 44.5 }));
        assert_eq!(r.calls(), ["pgrep -x fseventsd", "ps -o rss=,%cpu= -p 41831"]);
        // a locale with a decimal comma
        let r = Fake::new(&[("pgrep -x fseventsd", 0, "41831\n"), ("ps", 0, "13841152 140,2\n")]);
        assert_eq!(read(&r).unwrap().cpu, 140.2);
        // not running: pgrep finds none
        assert_eq!(read(&Fake::new(&[("pgrep", 1, "")])), Err("it isn't running".into()));
        // gone between the two: ps prints nothing
        let r = Fake::new(&[("pgrep -x fseventsd", 0, "41831\n"), ("ps", 1, "")]);
        assert!(read(&r).unwrap_err().starts_with("ps -p 41831 said"));
        assert!(read(&Fake::new(&[])).unwrap_err().starts_with("pgrep: no stand-in"));
    }

    /// The real pgrep and ps, reading only: root's fseventsd, as this user.
    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_s_fseventsd_is_read_without_root() {
        let r = read(&System).unwrap();
        assert!(r.pid > 1 && r.kb > 0 && r.cpu >= 0.0, "{r:?}");
    }

    #[test]
    fn sizes_as_people_read_them() {
        assert_eq!(size(11808), "12 MB");
        assert_eq!(size(RAISE_KB), "2.0 GB");
        assert_eq!(size(CLEAR_KB), "1.5 GB");
        assert_eq!(size(13_841_152), "13.2 GB");
    }
}
