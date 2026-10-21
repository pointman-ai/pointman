//! An app's own node is updated with the whole app (MB-548; James, thread 1018 [16923]–[16924]: "nodes should be able
//! to upgrade themselves"). A node that runs from Pointman.app/Contents/MacOS (report.rs `in_app`) is the app's, and
//! macOS starts only what the app registered there: replacing the binary inside it broke the Air's for good (1018
//! [16912]). So its update swaps in the whole signed app, as the app's own in-app update does
//! (macos/MessageBoardMac/Support/MacUpdates.swift; macupdate's note, 1018 [16950]):
//!
//! 1. **The newest build:** GitHub's list of pointman-ai/pointman-releases (public, no token). The newest
//!    `mac-<marketing>-<build>` release that's published and has `Pointman-<marketing>-<build>.dmg` and its
//!    `.dmg.sha256`, when its build is newer than the running app's CFBundleVersion, number by number. Health asks at
//!    most hourly.
//! 2. **Fetched and unpacked** in the node's own folder beside the app (`.pointman-node-update`, on its volume; never
//!    the app's ~/Library/Caches/ai.aurelio.messageboard.mac/Updates, so neither removes the other's copy): the DMG
//!    checked against its sha-256, mounted where only this sees it, the app copied out with ditto.
//! 3. **Checked:** its signature, strictly and everything in it, as Developer ID by Aurelio Inc. (23RJZS8Y6M, never
//!    the running app's team: a local build's is another, and a team change moves the app's Keychain and permissions),
//!    its bundle id, its build as the tag's, and Gatekeeper's assessment. Again just before the swap.
//! 4. **Swapped** in one rename with the app (renamex_np's RENAME_SWAP), only while the app there is still the build
//!    running; the old one is removed after. Then the app is opened, which registers its node again for the new build
//!    (nodeheal), and the node restarts.
//!
//! A step that fails leaves the app as it was and says which and why. The web and the programs are a [`World`], which
//! tests stand in for.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use super::common::{self, Ran, RunError, Runner};

/// GitHub's list of the download builds, newest first (public: no token).
pub const FEED: &str = "https://api.github.com/repos/pointman-ai/pointman-releases/releases?per_page=20";
/// Aurelio Inc.'s team, whose Developer ID signs the download.
pub const TEAM: &str = "23RJZS8Y6M";
pub const BUNDLE_ID: &str = "ai.aurelio.messageboard.mac";
/// The node's own folder, beside the app.
pub const STAGE: &str = ".pointman-node-update";
/// How long the list is kept (GitHub answers 60 an hour without a token).
pub const FEED_KEPT: Duration = Duration::from_secs(3600);

/// A download build of Pointman for Mac, as release.sh publishes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// mac-0.1.0-202610210530
    pub tag: String,
    /// 0.1.0: its CFBundleShortVersionString
    pub marketing: String,
    /// 202610210530: its CFBundleVersion
    pub build: String,
    /// Pointman-0.1.0-202610210530.dmg
    pub dmg_name: String,
    pub dmg: String,
    pub sha256: String,
}

// ------------------------------------------------------------------------------- which build is newer

/// "202610210530" → [202610210530], "1.2" → [1, 2]; None for anything that isn't numbers and dots.
pub fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten()).collect()
}

/// Whether build `candidate` is newer than `running`, number by number ("1.10" > "1.9"). One that isn't numbers is
/// never newer: nothing's offered rather than a guess.
pub fn is_newer(candidate: &str, running: &str) -> bool {
    let (Some(a), Some(b)) = (numbers(candidate), numbers(running)) else { return false };
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..a.len().max(b.len())).map(|i| (at(&a, i), at(&b, i))).find(|(x, y)| x != y).is_some_and(|(x, y)| x > y)
}

/// "mac-0.1.0-202610210530" → ("0.1.0", "202610210530"): release.sh's tag, mac-<marketing>-<build>.
pub fn version_of(tag: &str) -> Option<(String, String)> {
    let rest = tag.strip_prefix("mac-")?;
    let (marketing, build) = rest.rsplit_once('-')?;
    (!marketing.is_empty() && numbers(build).is_some()).then(|| (marketing.to_string(), build.to_string()))
}

/// The newest mac- release in GitHub's list (GET /repos/…/releases) that's published (not a draft or a prerelease)
/// and has its DMG and .sha256. None when there's none.
pub fn newest(list: &Value) -> Option<Release> {
    let mut best: Option<Release> = None;
    for r in list.as_array().into_iter().flatten() {
        if r["draft"] != false || r["prerelease"] != false {
            continue;
        }
        let Some((marketing, build)) = r["tag_name"].as_str().and_then(version_of) else { continue };
        let dmg_name = format!("Pointman-{marketing}-{build}.dmg");
        let url = |name: &str| {
            r["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name)?["browser_download_url"]
                .as_str()
                .filter(|u| u.starts_with("https://"))
                .map(str::to_string)
        };
        let (Some(dmg), Some(sha256)) = (url(&dmg_name), url(&format!("{dmg_name}.sha256"))) else { continue };
        if best.as_ref().is_some_and(|b| !is_newer(&build, &b.build)) {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or_default().to_string();
        best = Some(Release { tag, marketing, build, dmg_name, dmg, sha256 });
    }
    best
}

// ------------------------------------------------------------------------------- what's checked

/// The sha-256 a .sha256 file gives for `name` (shasum's "<hex>  <name>", or a bare hex); None when it gives
/// another file's or none.
pub fn expected_sha(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut parts = line.trim().splitn(2, ' ');
        let hex = parts.next()?.to_lowercase();
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let file = parts.next().map(|f| f.trim().trim_matches('*')).unwrap_or(name);
        (file == name).then_some(hex)
    })
}

/// Developer ID by `team`: Apple's anchor, its Developer ID intermediate and leaf, the leaf the team's (the
/// requirement a Developer ID signature carries).
pub fn developer_id(team: &str) -> String {
    format!(
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate \
         leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team}\""
    )
}

/// The CFBundleVersion of the app at `app`, from its Info.plist as it is now.
pub fn bundle_version(app: &Path) -> Option<String> {
    let bytes = std::fs::read(app.join("Contents/Info.plist")).ok()?;
    plist_string(&bytes, "CFBundleVersion")
}

/// A string at the top of a property list (XML or binary), as CoreFoundation reads it.
#[cfg(target_os = "macos")]
fn plist_string(bytes: &[u8], key: &str) -> Option<String> {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::propertylist::{create_with_data, kCFPropertyListImmutable, CFPropertyList};
    use core_foundation::string::CFString;
    let (list, _) = create_with_data(CFData::from_buffer(bytes), kCFPropertyListImmutable).ok()?;
    // SAFETY: just created, owned here (create rule)
    let list = unsafe { CFPropertyList::wrap_under_create_rule(list) };
    let dict: CFDictionary = list.downcast_into()?;
    // SAFETY: the dictionary just checked, its keys and values CF objects
    let dict: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(dict.as_concrete_TypeRef()) };
    dict.find(CFString::new(key))?.downcast::<CFString>().map(|s| s.to_string())
}

#[cfg(not(target_os = "macos"))]
fn plist_string(_: &[u8], _: &str) -> Option<String> {
    None
}

/// `new` and `app` trade places in one rename: nothing half-copied, on one volume.
#[cfg(target_os = "macos")]
fn rename_swap(new: &Path, app: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let (a, b) =
        (std::ffi::CString::new(new.as_os_str().as_bytes())?, std::ffi::CString::new(app.as_os_str().as_bytes())?);
    // SAFETY: two NUL-terminated paths
    match unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(not(target_os = "macos"))]
fn rename_swap(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "only a Mac swaps an app"))
}

// ------------------------------------------------------------------------------- the world

/// What an update uses of the machine: the web, and hdiutil, ditto, codesign, spctl and open. Tests give their own,
/// so none reaches the network, the real system or /Applications.
pub trait World: Send + Sync {
    /// `url`'s body into `out`, at most `limit` bytes; why not when it can't be reached or answers other than 2xx.
    fn get(&self, url: &str, accept: &str, limit: u64, out: &mut dyn Write) -> Result<(), String>;
    /// A program's answer (common::Runner's).
    fn run(&self, argv: &[String], timeout: Duration) -> Result<Ran, RunError>;
}

/// The real one: GitHub over the node's TLS, and the system's programs.
#[derive(Default)]
pub struct System {
    agent: OnceLock<Result<ureq::Agent, String>>,
}

impl World for System {
    fn get(&self, url: &str, accept: &str, limit: u64, out: &mut dyn Write) -> Result<(), String> {
        let agent = self.agent.get_or_init(|| {
            let tls = crate::cli::api::tls().map_err(|e| format!("no TLS: {e:#}"))?;
            Ok(ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_connect(Some(Duration::from_secs(30)))
                .timeout_recv_response(Some(Duration::from_secs(60)))
                .timeout_recv_body(Some(Duration::from_secs(1800)))
                .user_agent(format!("pointman-node/{}", env!("CARGO_PKG_VERSION")))
                .tls_config(tls)
                .build()
                .new_agent())
        });
        let agent = agent.as_ref().map_err(String::clone)?;
        let mut r = agent.get(url).header("Accept", accept).call().map_err(|e| format!("can't be reached ({e})"))?;
        let status = r.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("answered {status}"));
        }
        let mut body = r.body_mut().with_config().limit(limit).reader();
        std::io::copy(&mut body, out).map(|_| ()).map_err(|e| format!("broke off ({e})"))
    }

    fn run(&self, argv: &[String], timeout: Duration) -> Result<Ran, RunError> {
        common::System.run(argv, None, timeout)
    }
}

/// A file written through, hashed as it goes.
struct Hashed {
    file: std::fs::File,
    sha: Sha256,
}

impl Write for Hashed {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(b)?;
        self.sha.update(&b[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

// ------------------------------------------------------------------------------- the update

/// An app's own node's updates: the app it runs from, and GitHub's newest build, kept an hour.
pub struct AppSwap {
    /// The app the node runs from (/Applications/Pointman.app).
    pub app: PathBuf,
    /// Its build when the node started (CFBundleVersion): the one running.
    pub running: Option<String>,
    world: Arc<dyn World>,
    /// When the list was last asked, and its newest build then (None when it couldn't be read).
    feed: Mutex<Option<(Instant, Option<Release>)>>,
    /// One update at a time.
    going: Mutex<()>,
}

impl AppSwap {
    /// The app `exe` runs from, when it's an app's own node (report.rs `in_app`).
    pub fn of(exe: &Path, world: Arc<dyn World>) -> Option<AppSwap> {
        let app = exe.ancestors().nth(3).filter(|_| super::report::in_app(exe))?;
        Some(AppSwap::new(app.to_path_buf(), world))
    }

    pub fn new(app: PathBuf, world: Arc<dyn World>) -> AppSwap {
        let running = bundle_version(&app);
        AppSwap { app, running, world, feed: Mutex::new(None), going: Mutex::new(()) }
    }

    /// Asks GitHub for the newest build, at most hourly (a blocking call: off the runtime's threads). A list that
    /// couldn't be read offers nothing until the next.
    pub fn refresh(&self) {
        if self.feed.lock().unwrap().as_ref().is_some_and(|(at, _)| at.elapsed() < FEED_KEPT) {
            return;
        }
        let newest = self.newest().unwrap_or_else(|e| {
            warn!("appswap: {e}");
            None
        });
        *self.feed.lock().unwrap() = Some((Instant::now(), newest));
    }

    /// The newest build, from the last refresh, when it's newer than the one running.
    pub fn offer(&self) -> Option<Release> {
        let running = self.running.as_deref()?;
        let feed = self.feed.lock().unwrap();
        feed.as_ref().and_then(|(_, r)| r.clone()).filter(|r| is_newer(&r.build, running))
    }

    fn newest(&self) -> Result<Option<Release>, String> {
        let mut body = vec![];
        self.world
            .get(FEED, "application/vnd.github+json", 16 << 20, &mut body)
            .map_err(|e| format!("GitHub's list of releases {e}"))?;
        let list: Value =
            serde_json::from_slice(&body).map_err(|e| format!("GitHub's list of releases didn't read ({e})"))?;
        Ok(newest(&list))
    }

    /// The node's own folder, beside the app (so on its volume, for the swap).
    pub fn stage(&self) -> PathBuf {
        self.app.with_file_name(STAGE)
    }

    /// The newest build fetched, checked and swapped in for the app (a blocking call): which it is, or why not, with
    /// the app as it was.
    pub fn update(&self) -> Result<Release, String> {
        let Ok(_one) = self.going.try_lock() else { return Err("an update is going already".into()) };
        let app = self.app.display();
        let running = self.running.clone().ok_or_else(|| format!("{app}'s build couldn't be read"))?;
        let newest = self.newest()?;
        *self.feed.lock().unwrap() = Some((Instant::now(), newest.clone()));
        let r = newest.filter(|r| is_newer(&r.build, &running));
        let r = r.ok_or_else(|| format!("Pointman {running} is the newest build, so there's nothing to update"))?;
        let stage = self.stage();
        clear(&stage); // an earlier update's leftovers: the folder is the node's own
        let out = self.prepare(&r, &stage).and_then(|new| self.swap(&new, &r.build, &running));
        clear(&stage); // the old app, once swapped; the new one, if it wasn't
        out.map(|()| {
            info!("appswap: {} is in", r.tag);
            r
        })
    }

    /// Opens the app, which registers its node again for its build (nodeheal).
    pub fn reopen(&self) -> Result<(), String> {
        let app = self.app.to_string_lossy();
        self.tool(&["/usr/bin/open", "-a", &app], Duration::from_secs(30), "Opening Pointman").map(|_| ())
    }

    /// The release's app in `stage`, fetched, unpacked and checked.
    fn prepare(&self, r: &Release, stage: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(stage).map_err(|e| format!("{} couldn't be made ({e})", stage.display()))?;
        let dmg = stage.join(&r.dmg_name);
        self.fetch(r, &dmg)?;
        let app = self.unpack(&dmg, stage)?;
        let _ = std::fs::remove_file(&dmg);
        self.verify(&app, &r.build)?;
        Ok(app)
    }

    /// The release's DMG at `dmg`, once its sha-256 is the one published beside it.
    fn fetch(&self, r: &Release, dmg: &Path) -> Result<(), String> {
        let sha_name = format!("{}.sha256", r.dmg_name);
        let mut text = vec![];
        self.world
            .get(&r.sha256, "application/octet-stream", 64 << 10, &mut text)
            .map_err(|e| format!("{sha_name} {e}"))?;
        let want = expected_sha(&String::from_utf8_lossy(&text), &r.dmg_name)
            .ok_or_else(|| format!("{sha_name} gives no sha-256 for {}", r.dmg_name))?;
        let file = std::fs::File::create(dmg).map_err(|e| format!("{} couldn't be written ({e})", dmg.display()))?;
        let mut out = Hashed { file, sha: Sha256::new() };
        self.world
            .get(&r.dmg, "application/octet-stream", 4 << 30, &mut out)
            .map_err(|e| format!("{} {e}", r.dmg_name))?;
        out.file.sync_all().map_err(|e| format!("{} couldn't be written ({e})", dmg.display()))?;
        let have = format!("{:x}", out.sha.finalize());
        if have != want {
            return Err(format!("the download's sha-256 is {have}, not the {want} published with it"));
        }
        Ok(())
    }

    /// Pointman.app out of the DMG into `stage`: mounted read-only where Finder doesn't show it, copied with ditto,
    /// and put away again.
    fn unpack(&self, dmg: &Path, stage: &Path) -> Result<PathBuf, String> {
        let (mount, app) = (stage.join("mount"), stage.join("Pointman.app"));
        std::fs::create_dir_all(&mount).map_err(|e| format!("{} couldn't be made ({e})", mount.display()))?;
        let (dmg_s, mount_s) = (dmg.to_string_lossy(), mount.to_string_lossy());
        let attach =
            ["/usr/bin/hdiutil", "attach", &dmg_s, "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", &mount_s];
        self.tool(&attach, Duration::from_secs(120), "Opening the DMG")?;
        let inside = mount.join("Pointman.app");
        let copied = if inside.is_dir() {
            let (from, to) = (inside.to_string_lossy(), app.to_string_lossy());
            self.tool(&["/usr/bin/ditto", &from, &to], Duration::from_secs(600), "Copying Pointman out of the DMG")
        } else {
            Err("the DMG has no Pointman.app in it".into())
        };
        let detach = |force: bool| {
            let mut argv = vec!["/usr/bin/hdiutil", "detach", &mount_s];
            argv.extend(force.then_some("-force"));
            self.tool(&argv, Duration::from_secs(60), "Putting the DMG away")
        };
        if let Err(e) = detach(false).or_else(|_| detach(true)) {
            warn!("appswap: {e}");
        }
        copied.map(|_| app)
    }

    /// Whether `app` may go in as `build`: why not if not.
    fn verify(&self, app: &Path, build: &str) -> Result<(), String> {
        let path = app.to_string_lossy();
        let t = Duration::from_secs(300);
        let codesign = "/usr/bin/codesign";
        self.tool(&[codesign, "--verify", "--deep", "--strict", &path], t, "The new Pointman's signature check")?;
        let req = format!("-R={}", developer_id(TEAM));
        let what = format!("The check that the new Pointman is signed as Developer ID by Aurelio Inc. ({TEAM})");
        self.tool(&[codesign, "--verify", "--deep", "--strict", &req, &path], t, &what)?;
        let shown =
            self.tool(&[codesign, "--display", "--verbose=2", &path], t, "Reading the new Pointman's signature")?;
        let id = shown.lines().find_map(|l| l.strip_prefix("Identifier=")).map(str::trim).unwrap_or_default();
        if id != BUNDLE_ID {
            return Err(format!("the new app is {}, not {BUNDLE_ID}", if id.is_empty() { "unnamed" } else { id }));
        }
        // its Info.plist is the signed one: the signature's checked it, in a folder only this node writes
        match bundle_version(app) {
            Some(v) if v == build => {}
            v => {
                return Err(format!("the new Pointman says it's build {}, not {build}", v.as_deref().unwrap_or("none")))
            }
        }
        let spctl = ["/usr/sbin/spctl", "--assess", "--type", "execute", "-vv", &path];
        self.tool(&spctl, t, "Gatekeeper's check of the new Pointman").map(|_| ())
    }

    /// `new` in place of the app, in one rename that swaps the two, once it's checked again and as long as the app
    /// there is still build `running`: another build put there since (the app's own update's) stays.
    fn swap(&self, new: &Path, build: &str, running: &str) -> Result<(), String> {
        self.verify(new, build)?;
        let app = self.app.display();
        let there = bundle_version(&self.app);
        if there.as_deref() != Some(running) {
            let there = there.as_deref().unwrap_or("unknown");
            return Err(format!(
                "{app} is build {there} now, not {running}, the one running: it was replaced since, so it's left as it is"
            ));
        }
        let folder = self.app.parent().unwrap_or(Path::new("/")).display();
        rename_swap(new, &self.app).map_err(|e| format!("the new Pointman couldn't be put in {folder} ({e})"))?;
        info!("appswap: swapped {app}: build {build} for {running}");
        Ok(())
    }

    /// A program's output (stdout, then stderr), or what it said last as why `what` failed.
    fn tool(&self, argv: &[&str], timeout: Duration, what: &str) -> Result<String, String> {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let ran = self.world.run(&argv, timeout).map_err(|e| format!("{what} didn't run: {e}"))?;
        if !ran.ok() {
            let last = ran.tail(300);
            let why = last.lines().last().filter(|l| !l.trim().is_empty()).map(str::to_string);
            let why = why.unwrap_or_else(|| ran.code.map_or("it was killed".into(), |c| format!("it exited {c}")));
            return Err(format!("{what} didn't pass: {why}"));
        }
        Ok(format!("{}\n{}", ran.stdout, ran.stderr))
    }
}

/// Removes the node's folder, unless a DMG is still mounted in it (one that wouldn't be put away): that stays.
fn clear(stage: &Path) {
    let mount = stage.join("mount");
    if mount.exists() && std::fs::remove_dir(&mount).is_err() {
        warn!("appswap: {} is still mounted, so {} stays", mount.display(), stage.display());
        return;
    }
    let _ = std::fs::remove_dir_all(stage);
}

// ------------------------------------------------------------------------------- tests' world

/// A stand-in world: GitHub's answers from a table, and programs that act on the folders they're given (hdiutil
/// "mounts" a Pointman.app of `dmg_build`, ditto copies), each failing when asked to. What ran is kept, with the app's
/// build at that moment.
#[cfg(test)]
pub(crate) struct Fake {
    pub app: PathBuf,
    pub web: Urls,
    /// The build inside the DMG; None: there's no Pointman.app in it.
    pub dmg_build: Option<String>,
    pub identifier: String,
    /// Steps that fail: attach, detach, ditto, signature, team, spctl, open.
    pub fail: Vec<&'static str>,
    /// Each step run, as "<step> <the app's build then>", and each argv.
    pub ran: Mutex<Vec<(String, Vec<String>)>>,
    pub gets: Mutex<Vec<String>>,
}

#[cfg(test)]
pub(crate) type Urls = std::collections::HashMap<String, Vec<u8>>;

#[cfg(test)]
impl Fake {
    pub fn new(app: &Path) -> Fake {
        Fake {
            app: app.to_path_buf(),
            web: Urls::new(),
            dmg_build: None,
            identifier: BUNDLE_ID.into(),
            fail: vec![],
            ran: Mutex::default(),
            gets: Mutex::default(),
        }
    }

    /// A fake app of `build` at `app`: its Info.plist and a pointman-node saying `node`.
    pub fn make_app(app: &Path, build: &str, node: &str) {
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\
             <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>\
             <key>CFBundleVersion</key><string>{build}</string></dict></plist>\n"
        );
        std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
        std::fs::write(app.join("Contents/MacOS/pointman-node"), node).unwrap();
    }

    /// GitHub's list with one release of `build` in it, its DMG `dmg` and a .sha256 saying `sha` of it.
    pub fn publish(&mut self, build: &str, dmg: &[u8], sha: &str) {
        let name = format!("Pointman-0.1.0-{build}.dmg");
        let url = |n: &str| {
            format!("https://github.com/pointman-ai/pointman-releases/releases/download/mac-0.1.0-{build}/{n}")
        };
        let list = serde_json::json!([{"tag_name": format!("mac-0.1.0-{build}"), "draft": false, "prerelease": false,
            "assets": [{"name": name, "browser_download_url": url(&name)},
                       {"name": format!("{name}.sha256"), "browser_download_url": url(&format!("{name}.sha256"))}]}]);
        self.web.insert(FEED.into(), list.to_string().into_bytes());
        self.web.insert(url(&name), dmg.to_vec());
        self.web.insert(url(&format!("{name}.sha256")), format!("{sha}  {name}\n").into_bytes());
        self.dmg_build = Some(build.into());
    }

    pub fn steps(&self) -> Vec<String> {
        self.ran.lock().unwrap().iter().map(|(s, _)| s.clone()).collect()
    }
}

#[cfg(test)]
impl World for Fake {
    fn get(&self, url: &str, _: &str, _: u64, out: &mut dyn Write) -> Result<(), String> {
        self.gets.lock().unwrap().push(url.into());
        let body = self.web.get(url).ok_or("answered 404")?;
        out.write_all(body).map_err(|e| e.to_string())
    }

    fn run(&self, argv: &[String], _: Duration) -> Result<Ran, RunError> {
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        let step = match a.as_slice() {
            ["/usr/bin/hdiutil", "attach", ..] => "attach",
            ["/usr/bin/hdiutil", "detach", ..] => "detach",
            ["/usr/bin/ditto", ..] => "ditto",
            ["/usr/bin/codesign", "--display", ..] => "display",
            ["/usr/bin/codesign", .., r, _] if r.starts_with("-R=") => "team",
            ["/usr/bin/codesign", "--verify", ..] => "signature",
            ["/usr/sbin/spctl", ..] => "spctl",
            ["/usr/bin/open", ..] => "open",
            _ => return Err(RunError::Failed(format!("{}: not a program an update runs", a[0]))),
        };
        let build = bundle_version(&self.app).unwrap_or_default();
        self.ran.lock().unwrap().push((format!("{step} {build}"), argv.to_vec()));
        if self.fail.contains(&step) {
            return Ok(Ran { code: Some(1), stdout: String::new(), stderr: format!("{step}: refused") });
        }
        let path = |i: usize| PathBuf::from(a[i]);
        match step {
            "attach" => {
                if let Some(build) = &self.dmg_build {
                    Fake::make_app(&path(a.len() - 1).join("Pointman.app"), build, "new node");
                }
            }
            "detach" => {
                let _ = std::fs::remove_dir_all(path(2).join("Pointman.app"));
            }
            "ditto" => copy_dir(&path(1), &path(2)),
            "display" => {
                let stderr = format!("Executable={}\nIdentifier={}\nFormat=app bundle\n", a[3], self.identifier);
                return Ok(Ran { code: Some(0), stdout: String::new(), stderr });
            }
            _ => {}
        }
        Ok(Ran { code: Some(0), ..Ran::default() })
    }
}

#[cfg(test)]
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-appswap-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn builds_are_compared_number_by_number() {
        assert!(is_newer("202610210530", "202610210520"));
        assert!(!is_newer("202610210520", "202610210530"));
        assert!(!is_newer("202610210530", "202610210530"));
        assert!(is_newer("1.10", "1.9") && is_newer("1.2.1", "1.2") && is_newer("2", "1.9.9"));
        assert!(!is_newer("1.2.0", "1.2") && !is_newer("1.2", "1.2.0"), "a missing number is a 0");
        // anything that isn't digits is never newer, either way round
        for (a, b) in [("2026x", "1"), ("1", "2026x"), ("", "1"), ("1", ""), ("1..2", "1"), ("-2", "1"), ("+2", "1")] {
            assert!(!is_newer(a, b), "{a:?} vs {b:?}");
        }
        assert!(!is_newer("99999999999999999999999", "1"), "too big to be a number");
        assert_eq!(numbers("1.2"), Some(vec![1, 2]));
        assert_eq!(numbers("v1"), None);
    }

    #[test]
    fn a_tag_is_mac_marketing_build() {
        assert_eq!(version_of("mac-0.1.0-202610210530"), Some(("0.1.0".into(), "202610210530".into())));
        assert_eq!(version_of("mac-1.0-beta-7"), Some(("1.0-beta".into(), "7".into())));
        for not in ["mac-202610210530", "mac--5", "ios-0.1.0-202610210530", "mac-0.1.0-abc", "mac-0.1.0-", "0.1.0-1"] {
            assert_eq!(version_of(not), None, "{not}");
        }
    }

    #[test]
    fn the_newest_published_build_with_both_files_is_picked() {
        let url = |n: &str| format!("https://github.com/x/{n}");
        let release = |tag: &str, draft: bool, pre: bool, names: &[String]| {
            let assets: Vec<Value> =
                names.iter().map(|n| json!({"name": n, "browser_download_url": url(n), "size": 1})).collect();
            json!({"tag_name": tag, "draft": draft, "prerelease": pre, "assets": assets})
        };
        let both = |b: &str| vec![format!("Pointman-0.1.0-{b}.dmg"), format!("Pointman-0.1.0-{b}.dmg.sha256")];
        let list = json!([
            release("mac-0.1.0-900", true, false, &both("900")),       // a draft
            release("mac-0.1.0-800", false, true, &both("800")),       // a prerelease
            release("mac-0.1.0-700", false, false, &both("700")[..1]), // no .sha256
            release("mac-0.1.0-600", false, false, &both("599")),      // another build's files
            release("node-0.1.0-650", false, false, &both("650")),     // not a Mac app's
            release("mac-0.1.0-300", false, false, &both("300")),
            release("mac-0.1.0-500", false, false, &both("500")),
            release("mac-0.1.0-400", false, false, &both("400")),
        ]);
        let got = newest(&list).unwrap();
        assert_eq!((got.tag.as_str(), got.marketing.as_str(), got.build.as_str()), ("mac-0.1.0-500", "0.1.0", "500"));
        assert_eq!(got.dmg_name, "Pointman-0.1.0-500.dmg");
        assert_eq!((got.dmg, got.sha256), (url("Pointman-0.1.0-500.dmg"), url("Pointman-0.1.0-500.dmg.sha256")));
        assert_eq!(newest(&json!([])), None);
        assert_eq!(newest(&json!({"message": "API rate limit exceeded"})), None);
        // a release with no say on draft or prerelease isn't taken as published
        assert_eq!(newest(&json!([{"tag_name": "mac-0.1.0-1", "assets": []}])), None);
    }

    #[test]
    fn the_sha_file_says_the_dmg_s() {
        let hex = "ab".repeat(32);
        let name = "Pointman-0.1.0-500.dmg";
        assert_eq!(expected_sha(&format!("{hex}  {name}\n"), name), Some(hex.clone()));
        assert_eq!(expected_sha(&format!("{}  {name}", hex.to_uppercase()), name), Some(hex.clone()));
        assert_eq!(expected_sha(&format!("{hex} *{name}"), name), Some(hex.clone()), "shasum -b");
        assert_eq!(expected_sha(&format!("{hex}\n"), name), Some(hex.clone()), "a bare hash");
        let other = format!("{}  Pointman-0.1.0-499.dmg\n{hex}  {name}\n", "cd".repeat(32));
        assert_eq!(expected_sha(&other, name), Some(hex.clone()), "this file's line, not another's");
        assert_eq!(expected_sha(&format!("{}  Pointman-0.1.0-499.dmg", "cd".repeat(32)), name), None);
        assert_eq!(expected_sha(&format!("{}  {name}", &hex[..63]), name), None);
        assert_eq!(expected_sha(&format!("{}g  {name}", &hex[..63]), name), None);
        assert_eq!(expected_sha("", name), None);
    }

    #[test]
    fn the_requirement_is_aurelio_s_developer_id() {
        assert_eq!(
            developer_id(TEAM),
            "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate \
             leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"23RJZS8Y6M\""
        );
    }

    #[test]
    fn only_an_app_s_own_node_has_an_app() {
        let d = scratch("of");
        let world: Arc<dyn World> = Arc::new(Fake::new(&d));
        let s = AppSwap::of(&d.join("Applications/Pointman.app/Contents/MacOS/pointman-node"), world.clone()).unwrap();
        assert_eq!(s.app, d.join("Applications/Pointman.app"));
        assert_eq!(s.stage(), d.join("Applications/.pointman-node-update"), "beside the app, never the app's cache");
        assert_eq!(s.running, None, "no app there: no build, so nothing is ever newer");
        assert!(AppSwap::of(&d.join(".local/bin/pointman-node"), world).is_none());
    }

    /// /Applications in a scratch folder: Pointman.app of build 100, and GitHub with build 200 out.
    #[cfg(target_os = "macos")]
    fn applications(tag: &str) -> (PathBuf, Fake) {
        let d = scratch(tag);
        let app = d.join("Applications/Pointman.app");
        Fake::make_app(&app, "100", "old node");
        let mut fake = Fake::new(&app);
        let dmg = b"a DMG".to_vec();
        fake.publish("200", &dmg, &format!("{:x}", Sha256::digest(&dmg)));
        (app, fake)
    }

    #[cfg(target_os = "macos")]
    fn node_says(app: &Path) -> String {
        std::fs::read_to_string(app.join("Contents/MacOS/pointman-node")).unwrap()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_newer_build_is_swapped_in_whole_once_it_s_checked_twice() {
        let (app, fake) = applications("swap");
        let fake = Arc::new(fake);
        let s = AppSwap::new(app.clone(), fake.clone());
        assert_eq!(s.running.as_deref(), Some("100"));
        let r = s.update().unwrap();
        assert_eq!((r.tag.as_str(), r.build.as_str()), ("mac-0.1.0-200", "200"));
        assert_eq!((bundle_version(&app).as_deref(), node_says(&app).as_str()), (Some("200"), "new node"));
        assert!(!s.stage().exists(), "the old app went with the node's folder, after the swap");
        let names: Vec<_> =
            std::fs::read_dir(app.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(names, ["Pointman.app"]);
        // every check ran on the copy while the app was still the old one, and again just before the swap
        let checks = ["signature 100", "team 100", "display 100", "spctl 100"];
        let mut want = vec!["attach 100", "ditto 100", "detach 100"];
        want.extend(checks);
        want.extend(checks);
        assert_eq!(fake.steps(), want);
        let ran = fake.ran.lock().unwrap();
        let stage = s.stage();
        let argv = |i: usize| ran[i].1.clone();
        let (dmg, mount) = (stage.join("Pointman-0.1.0-200.dmg"), stage.join("mount"));
        let p = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(
            argv(0),
            [
                "/usr/bin/hdiutil",
                "attach",
                &p(&dmg),
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
                &p(&mount)
            ]
        );
        assert_eq!(argv(1), ["/usr/bin/ditto", &p(&mount.join("Pointman.app")), &p(&stage.join("Pointman.app"))]);
        assert_eq!(argv(2), ["/usr/bin/hdiutil", "detach", &p(&mount)]);
        let new = p(&stage.join("Pointman.app"));
        assert_eq!(argv(3), ["/usr/bin/codesign", "--verify", "--deep", "--strict", &new]);
        let req = format!("-R={}", developer_id(TEAM));
        assert_eq!(argv(4), ["/usr/bin/codesign", "--verify", "--deep", "--strict", &req, &new]);
        assert_eq!(argv(6), ["/usr/sbin/spctl", "--assess", "--type", "execute", "-vv", &new]);
        drop(ran);
        assert_eq!(*fake.gets.lock().unwrap(), [
            FEED.to_string(),
            "https://github.com/pointman-ai/pointman-releases/releases/download/mac-0.1.0-200/Pointman-0.1.0-200.dmg.sha256".into(),
            "https://github.com/pointman-ai/pointman-releases/releases/download/mac-0.1.0-200/Pointman-0.1.0-200.dmg".into(),
        ]);
        s.reopen().unwrap();
        assert_eq!(fake.ran.lock().unwrap().last().unwrap().1, ["/usr/bin/open", "-a", &p(&app)]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_step_that_fails_leaves_the_app_as_it_was_and_says_which() {
        type Setup = fn(&mut Fake, &Path);
        let cases: [(&str, Setup, &str); 11] = [
            ("sha", |f, _| f.publish("200", b"a DMG", &"0".repeat(64)), "the download's sha-256 is"),
            ("nosha", |f, _| f.publish("200", b"a DMG", "not a sha"), "gives no sha-256 for Pointman-0.1.0-200.dmg"),
            ("attach", |f, _| f.fail.push("attach"), "Opening the DMG didn't pass: attach: refused"),
            ("empty", |f, _| f.dmg_build = None, "the DMG has no Pointman.app in it"),
            ("ditto", |f, _| f.fail.push("ditto"), "Copying Pointman out of the DMG didn't pass"),
            ("signature", |f, _| f.fail.push("signature"), "signature check didn't pass: signature: refused"),
            ("team", |f, _| f.fail.push("team"), "signed as Developer ID by Aurelio Inc. (23RJZS8Y6M) didn't pass"),
            ("id", |f, _| f.identifier = "ai.example.other".into(), "the new app is ai.example.other, not"),
            ("build", |f, _| f.dmg_build = Some("199".into()), "the new Pointman says it's build 199, not 200"),
            ("spctl", |f, _| f.fail.push("spctl"), "Gatekeeper's check of the new Pointman didn't pass"),
            // the app put in another build since the node started (its own update)
            ("replaced", |_, app| Fake::make_app(app, "150", "the app's own update"), "is build 150 now, not 100"),
        ];
        for (tag, setup, said) in cases {
            let (app, mut fake) = applications(tag);
            let mut s = AppSwap::new(app.clone(), Arc::new(Fake::new(&app))); // build 100 running
            setup(&mut fake, &app);
            let fake = Arc::new(fake);
            s.world = fake.clone();
            let e = s.update().unwrap_err();
            assert!(e.contains(said), "{tag}: {e}");
            let (build, node) = if tag == "replaced" { ("150", "the app's own update") } else { ("100", "old node") };
            assert_eq!((bundle_version(&app).as_deref(), node_says(&app).as_str()), (Some(build), node), "{tag}");
            assert!(!s.stage().exists(), "{tag}: nothing left of it");
            let steps = fake.steps();
            if steps.iter().any(|s| s.starts_with("attach")) && tag != "attach" {
                assert!(steps.iter().any(|s| s.starts_with("detach")), "{tag}: the DMG is put away: {steps:?}");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_dmg_that_won_t_detach_keeps_its_folder() {
        let (app, mut fake) = applications("stuck");
        fake.fail.push("detach");
        let fake = Arc::new(fake);
        let s = AppSwap::new(app.clone(), fake.clone());
        // the stand-in "unmounts" only when detach passes: the mount still has the app in it
        let r = s.update().unwrap();
        assert_eq!(r.build, "200", "a DMG that stays mounted doesn't stop the update");
        assert_eq!(fake.steps()[..4], ["attach 100", "ditto 100", "detach 100", "detach 100"], "put away, then forced");
        assert!(s.stage().join("mount/Pointman.app").exists(), "never removed from under a mount");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_list_is_asked_at_most_hourly_and_offers_only_a_newer_build() {
        let (app, fake) = applications("feed");
        let fake = Arc::new(fake);
        let s = AppSwap::new(app.clone(), fake.clone());
        assert_eq!(s.offer(), None, "nothing until it's asked");
        s.refresh();
        s.refresh();
        assert_eq!(fake.gets.lock().unwrap().len(), 1, "kept an hour");
        assert_eq!(s.offer().map(|r| r.build), Some("200".into()));
        // the build running is the newest: nothing offered, and an update says so
        let (app, fake) = applications("same");
        Fake::make_app(&app, "200", "old node");
        let s = AppSwap::new(app.clone(), Arc::new(fake));
        s.refresh();
        assert_eq!(s.offer(), None);
        assert!(s.update().unwrap_err().contains("Pointman 200 is the newest build"));
        // a list that can't be read offers nothing, and an update says why
        let (app, _) = applications("down");
        let s = AppSwap::new(app.clone(), Arc::new(Fake::new(&app)));
        s.refresh();
        assert_eq!(s.offer(), None);
        assert_eq!(s.update().unwrap_err(), "GitHub's list of releases answered 404");
        assert_eq!(bundle_version(&app).as_deref(), Some("100"));
    }
}
