//! Pointman Next checking for a newer build of itself, as the Mac app's updater does (MB-548:
//! macos/MessageBoardMac/Support/MacUpdates.swift for the feed and the comparison, App/MacUpdater.swift for when it
//! checks and offers, Views/UpdatePrompt.swift for the words). **Checks and prompts only:** nothing is fetched,
//! unpacked, checked for its signature or swapped in. That comes with Next's own download build.
//!
//! - **One feed for both apps:** GitHub's list of pointman-ai/pointman-releases' releases (`FEED`, the Swift app's
//!   `MacUpdates.feed`), newest first. Until Next fetches it, the check reads a list in that shape: the fixture
//!   (`fixtures/releases.json`), or the file `POINTMAN_NEXT_RELEASES` names.
//! - **The same comparison:** a release is newer when its build number is, compared number by number (`is_newer`, the
//!   Swift app's `isNewer`); a build that isn't numbers is never newer. The newest published release with its DMG and
//!   its .sha256 is the one (`newest`, Swift's `newest(in:)`); a draft or a prerelease never is.
//! - **Next's own channel:** Next's releases are tagged `next-<marketing>-<build>` with `Pointman-Next-<marketing>-<build>.dmg`
//!   in them; the Mac app's are `mac-<marketing>-<build>` with `Pointman-<marketing>-<build>.dmg`. Each reads only its
//!   own tags (`Channel`): Swift's `version(of:)` takes `mac-` alone, so it never offers Next's, and Next never offers
//!   the Mac app's. `fixtures/swift_picks.txt` is what Swift's own code picked from the fixtures, before it was retired.

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;

/// GitHub's list of the releases, newest first (public: no token): the Swift app's `MacUpdates.feed`, which Next will
/// read too once it fetches
pub const FEED: &str = "https://api.github.com/repos/pointman-ai/pointman-releases/releases?per_page=20";
/// the list the check reads until then, in the feed's shape: both apps' releases, as one feed has them
pub const FIXTURE: &str = include_str!("../fixtures/releases.json");

/// the first check, after launch, and the next ones (MacUpdater's `first` and `every`)
pub const FIRST: Duration = Duration::from_secs(60);
pub const EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// the next after one that failed (MacUpdater's `retry`, MB-767)
pub const RETRY: Duration = Duration::from_secs(10 * 60);
/// the prompt waits until no key has been pressed for this long (MacUpdater's `quietFor`)
pub const QUIET_FOR: Duration = Duration::from_secs(30);
/// ↩ and Esc wait this long after it shows, so a key meant for something else doesn't answer it (`armAfter`)
pub const ARM_AFTER: Duration = Duration::from_millis(1200);

/// Whose releases: each app reads only its own tags from the one feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// the Mac app's (macos/Tools/release.sh): `mac-0.1.0-202610210530`, `Pointman-0.1.0-202610210530.dmg`
    Mac,
    /// Pointman Next's: `next-0.0.0-202611071030`, `Pointman-Next-0.0.0-202611071030.dmg`
    Next,
}

impl Channel {
    /// its tags start with this
    pub fn prefix(self) -> &'static str {
        match self {
            Channel::Mac => "mac-",
            Channel::Next => "next-",
        }
    }

    /// the DMG a release of it has
    pub fn dmg_name(self, marketing: &str, build: &str) -> String {
        match self {
            Channel::Mac => format!("Pointman-{marketing}-{build}.dmg"),
            Channel::Next => format!("Pointman-Next-{marketing}-{build}.dmg"),
        }
    }

    /// the app's name, as the prompt says it
    pub fn app(self) -> &'static str {
        match self {
            Channel::Mac => "Pointman",
            Channel::Next => "Pointman Next",
        }
    }
}

/// A release in the feed, as `MacRelease` has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// next-0.0.0-202611071030
    pub tag: String,
    /// 0.0.0
    pub marketing: String,
    /// 202611071030: the time it was built, in UTC (yyyyMMddHHmm)
    pub build: String,
    /// Pointman-Next-0.0.0-202611071030.dmg
    pub dmg_name: String,
    pub dmg: String,
    pub sha256: String,
    /// the DMG's bytes, as the list says
    pub size: u64,
}

impl Release {
    /// When it was built: its build number is the time in UTC, yyyyMMddHHmm (release.sh). None for any other number.
    pub fn built(&self) -> Option<jiff::Timestamp> {
        if self.build.len() != 12 || !self.build.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let d = jiff::civil::DateTime::strptime("%Y%m%d%H%M", &self.build).ok()?;
        d.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| z.timestamp())
    }
}

/// "202610210530" → [202610210530], "1.2" → [1, 2]; None for anything else: an empty part, a sign, a letter, or a
/// number too big (Swift's `numbers`).
pub fn numbers(version: &str) -> Option<Vec<u64>> {
    version
        .split('.')
        .map(|p| if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None })
        .collect()
}

/// Whether build `candidate` is newer than `running`: compared number by number ("202610210530", "1.2"), a missing
/// number as 0. One that isn't numbers is never newer: nothing's offered rather than a guess (Swift's `isNewer`).
pub fn is_newer(candidate: &str, running: &str) -> bool {
    let (Some(a), Some(b)) = (numbers(candidate), numbers(running)) else { return false };
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// "next-0.0.0-202611071030" → ("0.0.0", "202611071030") on Next's channel: `<prefix><marketing>-<build>`, the build
/// numbers. None for another channel's tag (Swift's `version(of:)`, which takes `mac-` alone).
pub fn version_of(tag: &str, channel: Channel) -> Option<(String, String)> {
    let rest = tag.strip_prefix(channel.prefix())?;
    let dash = rest.rfind('-')?;
    let (marketing, build) = (&rest[..dash], &rest[dash + 1..]);
    if marketing.is_empty() || numbers(build).is_none() {
        return None;
    }
    Some((marketing.to_string(), build.to_string()))
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

/// The newest release of `channel` in GitHub's list (GET /repos/…/releases) that's published (not a draft or a
/// prerelease) and has its DMG and .sha256; the first listed of two with the same build. None when there's none; why
/// not when the list doesn't read (GitHub's rate limit answers `{"message": …}`). Swift's `newest(in:)`.
pub fn newest(list: &[u8], channel: Channel) -> Result<Option<Release>, String> {
    let releases: Vec<Listed> =
        serde_json::from_slice(list).map_err(|e| format!("GitHub's list of releases didn't read: {e}."))?;
    let mut newest: Option<Release> = None;
    for r in releases.iter().filter(|r| !r.draft && !r.prerelease) {
        let Some((marketing, build)) = version_of(&r.tag_name, channel) else { continue };
        let name = channel.dmg_name(&marketing, &build);
        let sha_name = format!("{name}.sha256");
        let (Some(dmg), Some(sha)) = (r.assets.iter().find(|a| a.name == name), r.assets.iter().find(|a| a.name == sha_name))
        else {
            continue;
        };
        if newest.as_ref().is_some_and(|n| !is_newer(&build, &n.build)) {
            continue;
        }
        newest = Some(Release {
            tag: r.tag_name.clone(),
            marketing,
            build,
            dmg_name: name,
            dmg: dmg.browser_download_url.clone(),
            sha256: sha.browser_download_url.clone(),
            size: dmg.size,
        });
    }
    Ok(newest)
}

/// Where the check reads the list of releases from: this round, never the web.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feed {
    /// `FIXTURE`, built in
    Fixture,
    /// a file in the feed's shape (`POINTMAN_NEXT_RELEASES`)
    File(PathBuf),
}

impl Feed {
    /// `POINTMAN_NEXT_RELEASES`'s file when it's set, else the fixture.
    pub fn for_launch() -> Feed {
        match std::env::var("POINTMAN_NEXT_RELEASES") {
            Ok(p) if !p.is_empty() => Feed::File(p.into()),
            _ => Feed::Fixture,
        }
    }

    /// The list's bytes. A file that can't be read says why, as the check's failure.
    pub fn read(&self) -> Result<Vec<u8>, String> {
        match self {
            Feed::Fixture => Ok(FIXTURE.as_bytes().to_vec()),
            Feed::File(p) => std::fs::read(p).map_err(|e| format!("The list of releases ({}) couldn't be read: {e}.", p.display())),
        }
    }
}

/// This build's number, as releases are numbered (yyyyMMddHHmm): `POINTMAN_NEXT_BUILD` as Next was started, else as it
/// was built. A build made here without one has none, and has nothing to compare.
pub fn running_build() -> Option<String> {
    std::env::var("POINTMAN_NEXT_BUILD")
        .ok()
        .or_else(|| option_env!("POINTMAN_NEXT_BUILD").map(str::to_string))
        .filter(|b| !b.is_empty())
}

/// Why this build doesn't check, or None when it does: one with no build number has nothing to compare (MacUpdater's
/// `whyNot`; who signed it matters only once a build is put in, which Next doesn't do yet).
pub fn why_not(running: Option<&str>) -> Option<String> {
    match running {
        None => Some("This Pointman Next was built here without a build number, so it has nothing to compare. Next's release builds have one.".into()),
        Some(b) if numbers(b).is_none() => Some(format!("This Pointman Next's build ({b}) isn't a number, so it has nothing to compare.")),
        Some(_) => None,
    }
}

/// Where a check got to (MacUpdater's `State`, without fetching, ready and restarting).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking,
    /// a newer build is out
    Out(Release),
    /// the newest build is the one running, or older
    UpToDate,
    /// the check didn't work, and why
    Failed(String),
    /// this build doesn't check, and why
    NotChecked(String),
}

/// The prompt's button: OK (↩ or Esc), or Hide (Esc) while it's checking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Ok,
    Hide,
}

/// The updater's state, without the window: when to check, what was found, whether the prompt shows and what it says.
#[derive(Clone, Debug)]
pub struct Updater {
    pub channel: Channel,
    /// this build's number
    pub running: Option<String>,
    /// this build's version (CARGO_PKG_VERSION)
    pub marketing: String,
    pub feed: Feed,
    pub state: State,
    /// the prompt's showing
    pub prompting: bool,
    /// asked from Check for Updates…: the prompt shows each step and how it ended, not only a build that's out
    pub asked: bool,
    /// the build that's out whose prompt was closed: not offered again by itself (Check for Updates… shows it again)
    pub seen: Option<String>,
    /// when the last check started
    pub checked: Option<jiff::Timestamp>,
    /// `app.mac.updates` as this Mac reads it: off, only Check for Updates… checks
    pub automatic: bool,
    /// why this build doesn't check, or None
    pub why_not: Option<String>,
}

impl Updater {
    pub fn new(channel: Channel, running: Option<String>, marketing: &str, feed: Feed) -> Updater {
        let why_not = why_not(running.as_deref());
        Updater {
            channel,
            running,
            marketing: marketing.into(),
            feed,
            state: State::Idle,
            prompting: false,
            asked: false,
            seen: None,
            checked: None,
            automatic: true,
            why_not,
        }
    }

    /// Next as it was started: its build, `POINTMAN_NEXT_RELEASES` or the fixture.
    pub fn for_launch(marketing: &str) -> Updater {
        Updater::new(Channel::Next, running_build(), marketing, Feed::for_launch())
    }

    /// A check starting: asked (Check for Updates…), the prompt shows at once. The feed to read, off the window's
    /// thread, then `finish`; None when one's going already (the prompt shows that one) or this build doesn't check
    /// (the state says why).
    pub fn begin(&mut self, asked: bool, now: jiff::Timestamp) -> Option<Feed> {
        if asked {
            self.asked = true;
            self.prompting = true;
        }
        if self.state == State::Checking {
            return None;
        }
        if let Some(why) = &self.why_not {
            self.state = State::NotChecked(why.clone());
            return None;
        }
        self.state = State::Checking;
        self.checked = Some(now);
        Some(self.feed.clone())
    }

    /// The automatic check: only while `automatic` and this build checks. As `begin`.
    pub fn begin_by_itself(&mut self, now: jiff::Timestamp) -> Option<Feed> {
        if !self.automatic || self.why_not.is_some() {
            return None;
        }
        self.begin(false, now)
    }

    /// How the check ended, from what was read. True when a newer build should be offered once it's quiet: not when
    /// the prompt shows already (asked) or its prompt was closed before.
    pub fn finish(&mut self, read: Result<Vec<u8>, String>) -> bool {
        let found = read.and_then(|bytes| newest(&bytes, self.channel));
        self.state = match found {
            Err(why) => State::Failed(why),
            Ok(Some(r)) if self.running.as_deref().is_some_and(|run| is_newer(&r.build, run)) => State::Out(r),
            Ok(_) => State::UpToDate,
        };
        self.waiting()
    }

    /// Whether a build that's out waits to be offered: not while the prompt shows, nor once its prompt was closed.
    pub fn waiting(&self) -> bool {
        match &self.state {
            State::Out(r) => !self.prompting && self.seen.as_deref() != Some(r.build.as_str()),
            _ => false,
        }
    }

    /// The prompt shows: a build that's out and waiting, once it's quiet.
    pub fn offer(&mut self) {
        if self.waiting() {
            self.prompting = true;
        }
    }

    /// OK, Hide or Esc: the prompt closes, and a build that's out isn't offered again by itself.
    pub fn close(&mut self) {
        self.prompting = false;
        self.asked = false;
        if let State::Out(r) = &self.state {
            self.seen = Some(r.build.clone());
        }
    }

    /// How long until the next check, after one that ended in `state` (MacUpdater's `wait(after:)`): ten minutes after
    /// one that failed, or one Check for Updates… still has going; four hours otherwise.
    pub fn wait_after(state: &State) -> Duration {
        match state {
            State::Failed(_) | State::Checking => RETRY,
            _ => EVERY,
        }
    }

    pub fn busy(&self) -> bool {
        self.state == State::Checking
    }

    pub fn button(&self) -> Button {
        if self.busy() { Button::Hide } else { Button::Ok }
    }

    /// The prompt's title (UpdatePrompt's `title`).
    pub fn title(&self) -> String {
        let app = self.channel.app();
        match &self.state {
            State::Idle | State::Checking => "Checking for updates…".into(),
            State::Out(r) => format!("{app} {} is out", r.build),
            State::UpToDate => format!("{app} is up to date"),
            State::Failed(_) => format!("{app} couldn't check for updates"),
            State::NotChecked(_) => format!("This {app} doesn't check for updates"),
        }
    }

    /// The prompt's words, its times in this Mac's time zone (UpdatePrompt's `detail`).
    pub fn detail(&self) -> String {
        self.detail_in(&jiff::tz::TimeZone::system())
    }

    pub fn detail_in(&self, zone: &jiff::tz::TimeZone) -> String {
        let app = self.channel.app();
        let have = self.running.as_ref().map(|b| format!("You have {b}. ")).unwrap_or_default();
        match &self.state {
            State::Idle | State::Checking => format!("Looking at {app}'s newest build."),
            State::Out(r) => {
                let built = r.built().map(|t| format!("Built {}. ", t.to_zoned(zone.clone()).strftime("%-d %b at %H:%M"))).unwrap_or_default();
                format!("{built}{have}{app} can't fetch or install a build yet, so this only says it's there.")
            }
            State::UpToDate => format!("{have}That's the newest build of {app}."),
            State::Failed(why) => format!("{why} The {app} you have stays as it is."),
            State::NotChecked(why) => why.clone(),
        }
    }

    /// How the last check went, for Settings › General › Updates (UpdatesSection's `status`).
    pub fn status_in(&self, zone: &jiff::tz::TimeZone) -> String {
        let when = self.checked.map(|t| format!(" (at {})", t.to_zoned(zone.clone()).strftime("%H:%M"))).unwrap_or_default();
        match &self.state {
            State::Idle => "Not checked yet".into(),
            State::Checking => "Checking…".into(),
            State::Out(r) => format!("{} is out", r.build),
            State::UpToDate => format!("Up to date{when}"),
            State::Failed(why) => format!("Last check didn't work{when}: {why}"),
            State::NotChecked(_) => "Not checked: no build number".into(),
        }
    }

    pub fn status(&self) -> String {
        self.status_in(&jiff::tz::TimeZone::system())
    }

    /// This build, as Settings says it: "0.0.0 (202611061200)".
    pub fn this_build(&self) -> String {
        format!("{} ({})", self.marketing, self.running.as_deref().unwrap_or("no build number"))
    }

    /// Settings › General › Updates' footer.
    pub fn footer(&self) -> String {
        let app = self.channel.app();
        match &self.why_not {
            Some(why) => why.clone(),
            None => format!(
                "{app} checks its newest build a minute after it opens and every four hours, and says when there's a newer one. It can't fetch or install one yet. Its releases are tagged {}, so Pointman for Mac never offers them, and {app} never offers Pointman for Mac's.",
                self.channel.prefix()
            ),
        }
    }
}

/// Whether the prompt may show by itself now: no key for `QUIET_FOR`, no reply half typed, no other sheet up
/// (MacUpdater's `quiet`).
pub fn quiet(since_key: Duration, typing: bool, sheet_up: bool) -> bool {
    since_key >= QUIET_FOR && !typing && !sheet_up
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn at(s: &str) -> jiff::Timestamp {
        s.parse().unwrap()
    }

    // which build is newer: MacUpdatesTests' cases, as they are

    #[test]
    fn a_build_is_newer_by_its_number() {
        assert!(is_newer("202610210530", "202610210520"));
        assert!(!is_newer("202610210520", "202610210530"));
        assert!(!is_newer("202610210530", "202610210530"), "the same build isn't newer");
        assert!(is_newer("202610210530", "1"), "a build made here without a number (1) is older");
        assert!(is_newer("1.10", "1.9"), "number by number, not as text");
        assert!(!is_newer("1.0", "1"));
        assert!(!is_newer("20261021a", "1"), "one that isn't numbers is never newer");
        assert!(!is_newer("202610210530", "dev"));
        assert!(!is_newer("", "1"));
        assert!(!is_newer("-1", "1"));
        // and what Rust would take that Swift doesn't
        assert!(!is_newer("+2", "1"), "a sign isn't a number");
        assert!(!is_newer("1.", "1"), "nor an empty part");
        assert!(!is_newer("99999999999999999999", "1"), "nor one too big");
    }

    #[test]
    fn a_tag_is_its_channel_then_marketing_then_build() {
        assert_eq!(version_of("mac-0.1.0-202610210530", Channel::Mac), Some(("0.1.0".into(), "202610210530".into())));
        assert_eq!(version_of("cli-0.1.0-202610210530", Channel::Mac), None);
        assert_eq!(version_of("mac-202610210530", Channel::Mac), None);
        assert_eq!(version_of("mac-0.1.0-latest", Channel::Mac), None);
        assert_eq!(version_of("next-0.0.0-202611071030", Channel::Next), Some(("0.0.0".into(), "202611071030".into())));
        assert_eq!(version_of("next-202611071030", Channel::Next), None);
        // each channel reads only its own
        assert_eq!(version_of("next-0.0.0-202611071030", Channel::Mac), None);
        assert_eq!(version_of("mac-0.1.0-202610210530", Channel::Next), None);
        assert_eq!(version_of("next-mac-0.1.0-202610210530", Channel::Mac), None);
    }

    #[test]
    fn next_offers_its_own_newest_published_release_with_its_files() {
        let r = newest(&fixture("releases.json"), Channel::Next).unwrap().unwrap();
        assert_eq!(r.tag, "next-0.0.0-202611071030", "not a draft, a prerelease, one without its .sha256, the Mac app's or another kind");
        assert_eq!((r.marketing.as_str(), r.build.as_str()), ("0.0.0", "202611071030"));
        assert_eq!(r.dmg_name, "Pointman-Next-0.0.0-202611071030.dmg");
        assert_eq!(
            r.dmg,
            "https://github.com/pointman-ai/pointman-releases/releases/download/next-0.0.0-202611071030/Pointman-Next-0.0.0-202611071030.dmg"
        );
        assert!(r.sha256.ends_with("/Pointman-Next-0.0.0-202611071030.dmg.sha256"));
        assert_eq!(r.size, 41_250_331);
        assert_eq!(newest(b"[]", Channel::Next), Ok(None));
        let limited = newest(br#"{"message": "API rate limit exceeded"}"#, Channel::Next).unwrap_err();
        assert!(limited.starts_with("GitHub's list of releases didn't read:"), "{limited}");
    }

    /// The Mac app's own code (MacUpdates.swift, run before the Swift app was retired) picked what swift_picks.txt says
    /// from each list: Next's reading of the Mac's channel picks the same, and Swift never picked a next- tag.
    #[test]
    fn the_mac_channel_picks_what_the_mac_app_picks_and_never_nexts() {
        let picks = String::from_utf8(fixture("swift_picks.txt")).unwrap();
        let lines: Vec<(&str, &str)> = picks.lines().filter_map(|l| l.split_once(' ')).collect();
        assert_eq!(lines.len(), 3, "a line a list: {picks}");
        for (file, swift) in lines {
            let ours = newest(&fixture(file), Channel::Mac).unwrap().map(|r| r.tag).unwrap_or_else(|| "none".into());
            assert_eq!(ours, swift, "{file}");
            assert!(!swift.starts_with("next-"), "{file}: the Mac app offered Next's {swift}");
        }
        // and Next, on the same lists, never offers a mac- tag
        for file in ["releases.json", "releases_next_only.json", "releases_numbers.json"] {
            let ours = newest(&fixture(file), Channel::Next).unwrap().map(|r| r.tag);
            assert!(ours.as_deref().is_some_and(|t| t.starts_with("next-")), "{file}: {ours:?}");
        }
        assert_eq!(newest(&fixture("releases_numbers.json"), Channel::Next).unwrap().unwrap().tag, "next-0.2.0-1.10", "1.10 over 1.9; 1.10.0 is the same build, the first listed kept");
    }

    #[test]
    fn the_built_in_list_is_the_fixture_file() {
        assert_eq!(FIXTURE.as_bytes(), fixture("releases.json").as_slice());
        assert!(FEED.contains("pointman-ai/pointman-releases/releases"));
    }

    #[test]
    fn a_release_says_when_it_was_built() {
        let r = newest(FIXTURE.as_bytes(), Channel::Next).unwrap().unwrap();
        assert_eq!(r.built(), Some(at("2026-11-07T10:30:00Z")));
        let mut odd = r.clone();
        odd.build = "1.10".into();
        assert_eq!(odd.built(), None);
    }

    fn updater(running: Option<&str>) -> Updater {
        Updater::new(Channel::Next, running.map(str::to_string), "0.0.0", Feed::Fixture)
    }

    #[test]
    fn only_a_build_with_a_number_checks() {
        let mut none = updater(None);
        assert!(none.begin(true, at("2026-11-07T17:00:00Z")).is_none());
        assert!(matches!(&none.state, State::NotChecked(w) if w.contains("without a build number")));
        assert!(none.prompting, "asked: the prompt says why");
        assert_eq!(none.title(), "This Pointman Next doesn't check for updates");
        let mut dev = updater(Some("dev"));
        assert!(dev.begin_by_itself(at("2026-11-07T17:00:00Z")).is_none());
        assert_eq!(dev.state, State::Idle, "by itself, nothing shows");
        assert!(why_not(Some("dev")).unwrap().contains("(dev) isn't a number"));
        assert_eq!(why_not(Some("202611061200")), None);
    }

    #[test]
    fn a_newer_build_is_out_and_offered_once() {
        let mut u = updater(Some("202611061200"));
        let feed = u.begin_by_itself(at("2026-11-07T17:00:00Z")).expect("it checks");
        assert!(u.busy());
        assert_eq!(u.begin(false, at("2026-11-07T17:00:01Z")), None, "one at a time");
        assert!(u.finish(feed.read()), "offered once it's quiet");
        assert!(matches!(&u.state, State::Out(r) if r.build == "202611071030"));
        assert!(!u.prompting, "not yet: it waits for a quiet moment");
        u.offer();
        assert!(u.prompting);
        assert_eq!(u.title(), "Pointman Next 202611071030 is out");
        assert_eq!(
            u.detail_in(&jiff::tz::TimeZone::UTC),
            "Built 7 Nov at 10:30. You have 202611061200. Pointman Next can't fetch or install a build yet, so this only says it's there."
        );
        assert_eq!(u.button(), Button::Ok);
        u.close();
        assert!(!u.prompting);
        // four hours on, the same build: not offered again by itself
        let feed = u.begin_by_itself(at("2026-11-07T21:00:00Z")).unwrap();
        assert!(!u.finish(feed.read()), "its prompt was closed: not again");
        u.offer();
        assert!(!u.prompting && !u.waiting(), "nor by offer");
        // asked, it shows at once, and says it's out
        u.begin(true, at("2026-11-07T21:05:00Z")).map(|f| u.finish(f.read()));
        assert!(u.prompting && matches!(u.state, State::Out(_)));
    }

    #[test]
    fn up_to_date_failed_and_when_the_next_check_is() {
        let mut u = updater(Some("202611071030"));
        let feed = u.begin(true, at("2026-11-07T17:00:00Z")).unwrap();
        assert_eq!(u.button(), Button::Hide, "Hide while it checks");
        assert!(!u.finish(feed.read()), "the same build isn't newer");
        assert_eq!(u.state, State::UpToDate);
        assert_eq!(u.title(), "Pointman Next is up to date");
        assert_eq!(u.detail_in(&jiff::tz::TimeZone::UTC), "You have 202611071030. That's the newest build of Pointman Next.");
        assert_eq!(u.status_in(&jiff::tz::TimeZone::UTC), "Up to date (at 17:00)");
        assert_eq!(Updater::wait_after(&u.state), EVERY);
        let mut gone = updater(Some("202611061200"));
        gone.feed = Feed::File("/nonexistent/releases.json".into());
        let feed = gone.begin(true, at("2026-11-07T17:00:00Z")).unwrap();
        assert!(!gone.finish(feed.read()));
        let State::Failed(why) = &gone.state else { panic!("{:?}", gone.state) };
        assert!(why.starts_with("The list of releases (/nonexistent/releases.json) couldn't be read"), "{why}");
        assert_eq!(gone.title(), "Pointman Next couldn't check for updates");
        assert!(gone.detail_in(&jiff::tz::TimeZone::UTC).ends_with("The Pointman Next you have stays as it is."));
        assert_eq!(Updater::wait_after(&gone.state), RETRY, "tried again in ten minutes (MB-767)");
        assert_eq!(Updater::wait_after(&State::Checking), RETRY);
        assert_eq!(Updater::wait_after(&State::NotChecked("x".into())), EVERY);
    }

    #[test]
    fn off_only_check_for_updates_checks() {
        let mut u = updater(Some("202611061200"));
        u.automatic = false;
        assert!(u.begin_by_itself(at("2026-11-07T17:00:00Z")).is_none());
        assert_eq!(u.state, State::Idle);
        assert!(u.begin(true, at("2026-11-07T17:00:00Z")).is_some());
    }

    #[test]
    fn the_prompt_waits_for_a_quiet_moment() {
        assert!(quiet(QUIET_FOR, false, false));
        assert!(!quiet(Duration::from_secs(29), false, false), "a key less than 30 s ago");
        assert!(!quiet(Duration::from_secs(300), true, false), "a reply half typed");
        assert!(!quiet(Duration::from_secs(300), false, true), "another sheet up");
    }

    #[test]
    fn settings_say_this_build_and_how_it_checks() {
        let u = updater(Some("202611061200"));
        assert_eq!(u.this_build(), "0.0.0 (202611061200)");
        assert_eq!(u.status_in(&jiff::tz::TimeZone::UTC), "Not checked yet");
        assert!(u.footer().contains("tagged next-, so Pointman for Mac never offers them"));
        assert!(updater(None).footer().contains("without a build number"));
        assert_eq!(updater(None).this_build(), "0.0.0 (no build number)");
    }
}
