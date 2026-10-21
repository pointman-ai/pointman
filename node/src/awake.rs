//! Keeping a lane Mac awake (MB-577; shipwright, thread 1018 [17257]): a Mac that sleeps strands its jobs. On
//! 21 Oct James's MacBook Air took spawn 9261 at 08:22 and only ran it at 08:53, once it woke.
//!
//! - **The setting:** `keep_awake = true` in node.toml (`~/.config/pointman/node.toml`, this machine's own
//!   settings), `pointman config set node.keep_awake true` on the command line. Off by default.
//! - **On a Mac:** the node holds a power assertion that keeps the Mac from sleeping while it's idle
//!   (`PreventUserIdleSystemSleep`, as `caffeinate -i` does) for as long as it runs. The display still sleeps,
//!   and closing the lid still does (macOS's own rule). macOS lets go of it when the node exits.
//! - **Looked at every 2 s** (the file's size and time first), so turning it off lets go within 2 s.
//! - **Elsewhere** (Linux) it does nothing, and says so in the log and in node health.
//! - **Node health:** part `node/awake` while the setting is on: "keeps this Mac awake", or why it doesn't.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use tracing::{info, warn};

use crate::health::common::Part;

/// This machine's own settings: `node.*` on the command line (MB-368 brings the rest).
pub const FILE: &str = "node.toml";
/// The setting, in the file and after `node.` on the command line.
pub const KEY: &str = "keep_awake";
/// Its node health part, under the machine's `node`.
pub const PART: &str = "node/awake";
/// How often the node looks for an edit.
pub const EVERY: Duration = Duration::from_secs(2);
/// What the assertion says it's for (`pmset -g assertions` shows it).
#[cfg(target_os = "macos")]
const REASON: &str = "Pointman's node: node.keep_awake is on, so this Mac's jobs aren't left waiting while it sleeps";
/// What health and the log say on a machine whose node can't keep it awake.
const NOT_HERE: &str = "node.keep_awake is on, but only a Mac's node keeps its machine awake: it does nothing here";

/// `$XDG_CONFIG_HOME/pointman/node.toml`, else `~/.config/pointman/node.toml`.
pub fn path() -> PathBuf {
    crate::config::config_dir().join(FILE)
}

/// node.toml as far as the node reads it. A key it doesn't know is an error, so a typo isn't quietly a Mac
/// that sleeps.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct NodeToml {
    #[serde(default)]
    keep_awake: bool,
}

/// Whether node.toml turns keep_awake on: false with no file, why when it can't be read.
pub fn read(file: &Path) -> Result<bool, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("{}: {e}", tilde(file))),
    };
    toml::from_str::<NodeToml>(&text).map(|t| t.keep_awake).map_err(|e| format!("{}: {}", tilde(file), e.message()))
}

/// Writes node.toml with keep_awake set (Some) or back at its default (None), commented as app.toml is.
pub fn write(file: &Path, keep_awake: Option<bool>) -> Result<(), String> {
    let line = match keep_awake {
        Some(v) => format!("{KEY} = {v}"),
        None => format!("# {KEY} = false"),
    };
    let text = format!(
        "# This machine's node settings: `pointman config list node` shows them, `pointman config set node.<key>`\n\
         # changes one. The node looks at this file every 2 s.\n\
         \n\
         # Keep this Mac from sleeping while it's idle, as `caffeinate -i` does, for as long as the node runs, so\n\
         # its jobs don't wait for it to wake. The display still sleeps; closing the lid still does. Only a Mac.\n\
         #   takes:   true or false\n\
         #   default: false\n\
         {line}\n"
    );
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", tilde(dir)))?;
    }
    std::fs::write(file, text).map_err(|e| format!("{}: {e}", tilde(file)))
}

fn tilde(p: &Path) -> String {
    let home = crate::config::home();
    match p.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Holds and lets go of the assertion: IOKit on a Mac; tests a fake, never a real one.
pub trait Power: Send + Sync {
    /// The assertion's id, or why macOS refused it.
    fn hold(&self) -> Result<u32, String>;
    fn release(&self, id: u32);
}

/// This machine's: IOKit's on a Mac, none elsewhere.
pub fn power() -> Option<Arc<dyn Power>> {
    #[cfg(target_os = "macos")]
    return Some(Arc::new(iokit::IoKit));
    #[cfg(not(target_os = "macos"))]
    None
}

#[cfg(target_os = "macos")]
mod iokit {
    use core_foundation::base::TCFType;
    use core_foundation::string::{CFString, CFStringRef};

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        // IOPMLib.h: an IOReturn; the assertion's id (an IOPMAssertionID, uint32_t) out
        fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    /// kIOPMAssertionLevelOn
    const LEVEL_ON: u32 = 255;

    pub struct IoKit;

    impl super::Power for IoKit {
        fn hold(&self) -> Result<u32, String> {
            // kIOPMAssertPreventUserIdleSystemSleep's value
            let kind = CFString::from_static_string("PreventUserIdleSystemSleep");
            let name = CFString::new(super::REASON);
            let mut id = 0u32;
            // SAFETY: two CFStrings that outlive the call, and an id to fill
            let r = unsafe {
                IOPMAssertionCreateWithName(kind.as_concrete_TypeRef(), LEVEL_ON, name.as_concrete_TypeRef(), &mut id)
            };
            if r == 0 {
                Ok(id)
            } else {
                Err(format!("macOS refused the power assertion (IOReturn {r:#x})"))
            }
        }

        fn release(&self, id: u32) {
            // SAFETY: an id IOPMAssertionCreateWithName gave, released once
            let r = unsafe { IOPMAssertionRelease(id) };
            if r != 0 {
                tracing::warn!("keep awake: letting go of power assertion {id} failed (IOReturn {r:#x})");
            }
        }
    }
}

#[derive(Default)]
struct State {
    /// The file's size and time when last read; None before that, or with no file.
    seen: Option<(u64, SystemTime)>,
    read_once: bool,
    /// What node.toml says.
    on: bool,
    /// Why node.toml can't be read, or why macOS refused.
    error: Option<String>,
    /// The assertion held now.
    held: Option<u32>,
}

/// node.keep_awake, followed: holds the assertion while the setting is on.
pub struct Keeper {
    file: PathBuf,
    power: Option<Arc<dyn Power>>,
    state: Mutex<State>,
}

impl Keeper {
    pub fn new(file: PathBuf, power: Option<Arc<dyn Power>>) -> Arc<Keeper> {
        Arc::new(Keeper { file, power, state: Mutex::default() })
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

    /// Reads node.toml when its size or time changed (or it came or went), and holds or lets go to match. A file
    /// that can't be read lets go: the setting is off until it's fixed.
    pub fn look(&self) {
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
        match read(&self.file) {
            Ok(on) => self.set(on, None),
            Err(e) => {
                let said = self.state.lock().unwrap().error.as_deref() == Some(e.as_str());
                if !said {
                    warn!("keep awake: {e}; off until that's fixed");
                }
                self.set(false, Some(e));
            }
        }
    }

    /// Holds the assertion while `on`, else lets go of it.
    pub fn set(&self, on: bool, error: Option<String>) {
        let mut st = self.state.lock().unwrap();
        let was = st.on;
        st.on = on;
        match (on, st.held, &self.power) {
            (true, None, Some(p)) => match p.hold() {
                Ok(id) => {
                    info!("keep awake: node.keep_awake is on; this Mac won't sleep while it's idle (assertion {id})");
                    st.held = Some(id);
                    st.error = error;
                }
                Err(e) => {
                    if st.error.as_deref() != Some(e.as_str()) {
                        warn!("keep awake: {e}");
                    }
                    st.error = Some(e);
                }
            },
            (true, Some(_), Some(_)) => st.error = error,
            (true, _, None) => {
                if !was {
                    info!("keep awake: {NOT_HERE}");
                }
                st.error = error;
            }
            (false, held, _) => {
                if let (Some(id), Some(p)) = (held, &self.power) {
                    p.release(id);
                    info!("keep awake: node.keep_awake is off; this Mac sleeps as it's set to again");
                }
                st.held = None;
                st.error = error;
            }
        }
    }

    /// Whether the assertion is held now.
    pub fn holding(&self) -> bool {
        self.state.lock().unwrap().held.is_some()
    }

    /// Part `node/awake`, while the setting is on or node.toml is wrong; None otherwise.
    pub fn part(&self) -> Option<Part> {
        let st = self.state.lock().unwrap();
        let mut p = Part::new(PART, "node").name("keep awake");
        p.parent = Some("node".into());
        match (&st.error, st.held, st.on, self.power.is_some()) {
            (Some(e), None, _, _) => Some(p.state("failing").why(Some(e.clone()))),
            (_, Some(_), _, _) => Some(p.why(Some("keeps this Mac awake (node.keep_awake)".into()))),
            (None, None, true, false) => Some(p.why(Some(NOT_HERE.into()))),
            _ => None,
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let held = self.state.get_mut().map(|s| s.held.take()).ok().flatten();
        if let (Some(id), Some(p)) = (held, &self.power) {
            p.release(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Counts holds and releases, and refuses when told to: never a real assertion.
    #[derive(Default)]
    struct Fake {
        next: AtomicU32,
        held: Mutex<Vec<u32>>,
        released: Mutex<Vec<u32>>,
        refuse: Mutex<Option<String>>,
    }

    impl Power for Fake {
        fn hold(&self) -> Result<u32, String> {
            if let Some(e) = self.refuse.lock().unwrap().clone() {
                return Err(e);
            }
            let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
            self.held.lock().unwrap().push(id);
            Ok(id)
        }
        fn release(&self, id: u32) {
            self.released.lock().unwrap().push(id);
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-awake-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join(FILE)
    }

    /// The file written again with another size, so a look within the same second still sees the edit.
    fn edit(file: &Path, v: Option<bool>, pad: usize) {
        write(file, v).unwrap();
        let mut text = std::fs::read_to_string(file).unwrap();
        text.push_str(&"\n".repeat(pad));
        std::fs::write(file, text).unwrap();
    }

    #[test]
    fn the_file_says_on_or_off_and_a_typo_is_an_error() {
        let f = scratch("read");
        assert_eq!(read(&f), Ok(false), "no file: off");
        write(&f, Some(true)).unwrap();
        assert_eq!(read(&f), Ok(true));
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("#   default: false\nkeep_awake = true\n"), "{text}");
        write(&f, None).unwrap();
        assert_eq!(read(&f), Ok(false), "back at its default");
        assert!(std::fs::read_to_string(&f).unwrap().contains("\n# keep_awake = false\n"));
        std::fs::write(&f, "keep_awak = true\n").unwrap();
        assert!(read(&f).unwrap_err().contains("unknown field `keep_awak`"));
        std::fs::write(&f, "keep_awake = \"yes\"\n").unwrap();
        assert!(read(&f).unwrap_err().contains("node.toml"));
    }

    #[test]
    fn on_holds_the_assertion_and_off_lets_go() {
        let f = scratch("onoff");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        k.look();
        assert!(!k.holding() && k.part().is_none(), "no file: nothing held, no part");

        edit(&f, Some(true), 0);
        k.look();
        assert!(k.holding());
        assert_eq!(*fake.held.lock().unwrap(), [1]);
        let p = k.part().unwrap().value();
        assert_eq!(
            (p["id"].as_str(), p["parent"].as_str(), p["state"].as_str()),
            (Some(PART), Some("node"), Some("ok"))
        );
        assert_eq!(p["why"], "keeps this Mac awake (node.keep_awake)");
        k.look();
        assert_eq!(*fake.held.lock().unwrap(), [1], "unchanged: held once");

        edit(&f, Some(false), 1);
        k.look();
        assert!(!k.holding() && k.part().is_none());
        assert_eq!(*fake.released.lock().unwrap(), [1]);

        edit(&f, Some(true), 2);
        k.look();
        assert_eq!(*fake.held.lock().unwrap(), [1, 2], "on again: a new one");
        std::fs::remove_file(&f).unwrap();
        k.look();
        assert!(!k.holding(), "the file gone: off");
        assert_eq!(*fake.released.lock().unwrap(), [1, 2]);

        edit(&f, Some(true), 3);
        k.look();
        drop(k);
        assert_eq!(*fake.released.lock().unwrap(), [1, 2, 3], "let go when the node stops");
    }

    #[test]
    fn a_wrong_file_or_a_refusal_is_said_in_health() {
        let f = scratch("wrong");
        let fake = Arc::new(Fake::default());
        let k = Keeper::new(f.clone(), Some(fake.clone()));
        edit(&f, Some(true), 0);
        k.look();
        std::fs::write(&f, "keep_awake = 1\n").unwrap();
        k.look();
        assert!(!k.holding(), "a file that can't be read lets go");
        let p = k.part().unwrap().value();
        assert_eq!(p["state"], "failing");
        assert!(p["why"].as_str().unwrap().contains("node.toml"), "{p}");

        *fake.refuse.lock().unwrap() = Some("macOS refused the power assertion (IOReturn 0xe00002c2)".into());
        edit(&f, Some(true), 4);
        k.look();
        assert!(!k.holding());
        let p = k.part().unwrap().value();
        assert_eq!(
            (p["state"].as_str(), p["why"].as_str()),
            (Some("failing"), Some("macOS refused the power assertion (IOReturn 0xe00002c2)"))
        );
    }

    #[test]
    fn a_machine_that_isnt_a_mac_does_nothing_and_says_so() {
        let f = scratch("linux");
        let k = Keeper::new(f.clone(), None);
        edit(&f, Some(true), 0);
        k.look();
        assert!(!k.holding());
        let p = k.part().unwrap().value();
        assert_eq!((p["state"].as_str(), p["why"].as_str()), (Some("ok"), Some(NOT_HERE)));
        edit(&f, Some(false), 1);
        k.look();
        assert!(k.part().is_none());
    }
}
