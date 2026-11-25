//! VEL-105 step 2: Settings › Account's writes and words, as the Swift app has them: Pair a Device (Pairing.swift's
//! PairDeviceView: a code another device scans, CreatePairing), Remove a device (TrustedDevices.swift's DevicesSection:
//! the owner's check, then LeaveDevice signed for one that's in or DeleteDevice for one that isn't, and its own
//! sign-in ended), Sign Out on another app (SignedInApps.swift: DeleteApp, at once), and Sign Out of this Mac
//! (SettingsPageContent.swift's SignOutSection: Next forgets its token; the device key stays).

use crate::approvals::{device_name, is_in, plain};
use crate::pb;

// ---------------------------------------------------------------- Pair a Device

/// A code another device scans (CreatePairing): its link, and when it stops working.
#[derive(Clone, Debug, PartialEq)]
pub struct Pairing {
    pub code: String,
    /// pointman://pair?url=…&code=…: shown as a QR
    pub link: String,
    /// unix seconds; 0: core didn't say (ten minutes, as Swift takes it)
    pub expires: f64,
}

impl Pairing {
    pub fn of(p: &pb::Pairing, now: f64) -> Pairing {
        let expires = p.expires_at.as_option().map(|t| t.seconds as f64 + f64::from(t.nanos) / 1e9).unwrap_or(now + 600.);
        Pairing { code: p.code.clone(), link: p.link.clone(), expires }
    }

    /// Whole seconds it still works at `now`; None once it's expired (Pairing.left).
    pub fn left(&self, now: f64) -> Option<i64> {
        let left = (self.expires - now).ceil() as i64;
        (left > 0).then_some(left)
    }
}

/// What Pair a Device says above the code (PairDeviceView).
pub const PAIR_WORDS: &str = "On your new iPad, iPhone or Mac, open Pointman and scan this code, or use the Camera app. That device signs in as you, and shows in Settings › Account & devices.";
/// Its words once the code has expired.
pub const PAIR_EXPIRED: &str = "This code has expired.";
/// The start of the line when core won't make a code.
pub const PAIR_REFUSED: &str = "Couldn't make a code";

// ---------------------------------------------------------------- Remove

/// What Remove does about a device's sign-in to the board, which is apart from its key (DeviceNetwork.SignIn).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignIn {
    /// nothing to say: this device, or one with no sign-in of its own listed
    None,
    /// a machine's key: its node stays connected
    Node,
    /// it shares this device's sign-in, so it stays signed in
    SharesThis,
    /// its own sign-in, ended with it (DeleteApp on this app id)
    SignsOut(String),
}

/// How `d`'s sign-in goes when it's removed (DeviceNetwork.signIn).
pub fn sign_in_of(d: &pb::Device, devices: &[pb::Device]) -> SignIn {
    if d.kind == pb::device::Kind::KIND_MACHINE {
        return SignIn::Node;
    }
    if d.current {
        return SignIn::None;
    }
    let Some(app) = d.app.as_option().map(|a| a.id.clone()).filter(|a| !a.is_empty()) else { return SignIn::None };
    let this = devices.iter().find(|x| x.current).and_then(|x| x.app.as_option().map(|a| a.id.clone()));
    if this.as_deref() == Some(app.as_str()) { SignIn::SharesThis } else { SignIn::SignsOut(app) }
}

/// The devices that leave with `d`: those it let in, and those they let in (DeviceNetwork.leavingWith).
pub fn leaving_with(d: &pb::Device, devices: &[pb::Device]) -> Vec<pb::Device> {
    let mut out: Vec<pb::Device> = vec![];
    let mut next = vec![d.fingerprint.clone()];
    while let Some(fp) = next.pop() {
        for x in devices {
            let by = x.approved_by.as_deref().is_some_and(|by| plain(by) == plain(&fp));
            if by && x.id != d.id && !out.iter().any(|o| o.id == x.id) {
                out.push(x.clone());
                next.push(x.fingerprint.clone());
            }
        }
    }
    out
}

/// Remove's question: "Remove James's iPad?"
pub fn remove_ask(d: &pb::Device) -> String {
    format!("Remove {}?", device_name(d))
}

/// Remove's yes (DevicesSection.removeTitle): "Remove and Sign Out" when its own sign-in ends with it.
pub fn remove_title(d: &pb::Device, devices: &[pb::Device]) -> &'static str {
    if matches!(sign_in_of(d, devices), SignIn::SignsOut(_)) { "Remove and Sign Out" } else { "Remove" }
}

/// What Remove says it does before it's done (DevicesSection.removing): each device that leaves with it, and what
/// happens to its sign-in to the board.
pub fn removing(d: &pb::Device, devices: &[pb::Device]) -> String {
    let name = device_name(d);
    let s = sign_in_of(d, devices);
    if !is_in(d) {
        if matches!(s, SignIn::SignsOut(_)) {
            return format!("{name} comes off your list and is signed out of the board: it needs a new pairing to come back.");
        }
        return format!("{name} comes off your list. If it's yours, it shows again when its app next starts.{}", signed_in(&s));
    }
    let mut words = format!("{name} leaves every machine within a minute.");
    let with = leaving_with(d, devices);
    if !with.is_empty() {
        let names: Vec<String> = with.iter().map(|x| if x.current { format!("{} (this device)", device_name(x)) } else { device_name(x) }).collect();
        words += &format!(" So do the devices it let in: {}.", names.join(", "));
    }
    if d.state == pb::device::State::STATE_ROOT {
        words += &format!(" A machine that pinned it keeps it, though: run `pointman devices remove {}` at each too.", plain(&d.fingerprint));
    }
    if d.current || with.iter().any(|x| x.current) {
        words += " This device then opens nothing until another of yours lets it in again.";
    }
    words + &signed_in(&s)
}

/// The sign-in, in one line: what stays, or what goes (DevicesSection.signedIn).
fn signed_in(s: &SignIn) -> String {
    match s {
        SignIn::SignsOut(_) => " It's signed out of the board too, and needs a new pairing to come back.".into(),
        SignIn::SharesThis => " It stays signed in to the board: it shares this device's sign-in. Pair it again (Pair a device) to give it its own.".into(),
        SignIn::Node => " Its node stays connected to the board.".into(),
        SignIn::None => String::new(),
    }
}

/// The start of the line when core turns a Remove down.
pub const REMOVE_REFUSED: &str = "Couldn't remove it";

// ---------------------------------------------------------------- Sign Out

/// Sign Out on another app (SignedInApps.swift's button).
pub const SIGN_OUT_APP: &str = "Sign Out";
/// The start of the line when core turns an app's Sign Out down.
pub const SIGN_OUT_APP_REFUSED: &str = "Couldn't sign it out";
/// Sign Out of this Mac's button, its question and what it says (SignOutSection, the Mac's words).
pub const SIGN_OUT_HERE: &str = "Sign Out of This Mac…";
pub const SIGN_OUT_ASK: &str = "Sign out of this board?";
pub const SIGN_OUT_WORDS: &str =
    "To connect again, pair from another of your devices (Settings › Account & devices › Pair a Device) or with `pointman pair`.";
pub const SIGN_OUT_YES: &str = "Sign Out";

// ---------------------------------------------------------------- the profile picture

/// Its button: Choose Photo… with none, Change Photo… with one (ProfilePictureSection).
pub fn photo_button(has: bool) -> &'static str {
    if has { "Change Photo…" } else { "Choose Photo…" }
}
/// What a file that isn't a picture says (ProfilePictureSection.upload).
pub const AVATAR_UNREADABLE: &str = "Couldn't read that image.";
/// The section's footer.
pub const PHOTO_FOOTER: &str = "Your photo shows beside your name everywhere. Agents have theirs drawn by the board.";
/// The start of the line when core turns the picture down.
pub const AVATAR_REFUSED: &str = "Couldn't change your photo";

// ---------------------------------------------------------------- the fixture's

/// The fixture board's Account writes, as core's answers would have them, kept for tests: the codes made, the apps
/// signed out, whether this Mac signed out; `refuse`: core's words for the next write, which then changes nothing.
#[derive(Clone, Debug, Default)]
pub struct FixtureAccount {
    pub pairing: Option<Result<Pairing, String>>,
    pub pairings_made: u32,
    pub apps_out: Vec<String>,
    pub signed_out_here: bool,
    pub sign_outs: u64,
    pub refuse: Option<String>,
    /// your picture as set here: Some(Some(url)) set, Some(None) taken off, None as the fixture has it
    pub avatar: Option<Option<String>>,
}

impl FixtureAccount {
    /// A code at once, good for ten minutes from `now`.
    pub fn make_pairing(&mut self, now: f64) -> Result<(), String> {
        if let Some(why) = self.refuse.take() {
            self.pairing = Some(Err(why.clone()));
            return Err(format!("{PAIR_REFUSED}: {why}"));
        }
        self.pairings_made += 1;
        let code = format!("PAIR{}", self.pairings_made);
        self.pairing = Some(Ok(Pairing { link: format!("pointman://pair?url=https%3A%2F%2Fpointman.ai&code={code}"), code, expires: now + 600. }));
        Ok(())
    }

    pub fn sign_out_app(&mut self, apps: &[pb::App], id: &str) -> Result<(), String> {
        let a = apps.iter().find(|a| a.id == id).ok_or("That app isn't signed in any more.")?;
        if a.current {
            return Err("That's this app: use Sign Out of This Mac.".into());
        }
        if let Some(why) = self.refuse.take() {
            return Err(format!("{SIGN_OUT_APP_REFUSED}: {why}"));
        }
        self.apps_out.push(id.to_string());
        Ok(())
    }

    /// A picture from `path`: one whose name says it's an image (the fixture doesn't decode it), else Swift's words.
    pub fn set_avatar(&mut self, path: &std::path::Path) -> Result<(), String> {
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).unwrap_or_default();
        if !["jpg", "jpeg", "png", "heic", "gif", "webp", "tiff"].contains(&ext.as_str()) {
            return Err(AVATAR_UNREADABLE.into());
        }
        self.avatar = Some(Some("https://pointman.ai/avatars/james.webp".into()));
        Ok(())
    }

    /// You, with the picture as set here.
    pub fn profile(&self, mut me: pb::Member) -> pb::Member {
        if let Some(a) = &self.avatar {
            me.avatar_url = a.clone();
        }
        me
    }

    /// The apps as core lists them now: those signed out here gone.
    pub fn apps(&self, mut list: Vec<pb::App>) -> Vec<pb::App> {
        list.retain(|a| !self.apps_out.contains(&a.id));
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> Vec<pb::Device> {
        crate::settings_fixture::devices()
    }

    /// Remove's words are Swift's: a waiting device comes off the list; one that's in leaves every machine, with the
    /// devices it let in, and a pinned one stays pinned at its machines; a machine's key keeps its node connected.
    #[test]
    fn removes_words_say_what_goes_with_it() {
        let all = devices();
        let ipad = all.iter().find(|d| d.id == "dev_13").unwrap();
        assert_eq!(remove_ask(ipad), "Remove James's iPad?");
        assert_eq!(remove_title(ipad, &all), "Remove");
        assert_eq!(removing(ipad, &all), "James's iPad comes off your list. If it's yours, it shows again when its app next starts.");
        // the Mac mini (pinned, this device) let the iPhone in
        let mini = all.iter().find(|d| d.id == "dev_11").unwrap();
        let words = removing(mini, &all);
        assert!(words.starts_with("James's Mac mini leaves every machine within a minute. So do the devices it let in: James's iPhone."), "{words}");
        assert!(words.contains("run `pointman devices remove 1A2B-3C4D-5E6F-7A8B` at each too"), "pinned: {words}");
        assert!(words.contains("This device then opens nothing"), "{words}");
        let nixos = all.iter().find(|d| d.id == "dev_14").unwrap();
        assert!(removing(nixos, &all).ends_with(" Its node stays connected to the board."));
        assert_eq!(leaving_with(mini, &all).iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), vec!["dev_12"]);
    }

    /// A device with its own sign-in is signed out with it ("Remove and Sign Out"); one sharing this device's stays.
    #[test]
    fn a_devices_own_sign_in_goes_with_it() {
        let mut all = devices();
        let with_app = |d: &pb::Device, app: &str| -> pb::Device {
            let mut v = serde_json::to_value(d).unwrap();
            v["app"] = serde_json::json!({"id": app});
            serde_json::from_value(v).unwrap()
        };
        let ipad = with_app(all.iter().find(|d| d.id == "dev_13").unwrap(), "app_7");
        let mini = with_app(all.iter().find(|d| d.id == "dev_11").unwrap(), "app_1");
        all.retain(|d| d.id != "dev_13" && d.id != "dev_11");
        all.push(ipad.clone());
        all.push(mini);
        assert_eq!(sign_in_of(&ipad, &all), SignIn::SignsOut("app_7".into()));
        assert_eq!(remove_title(&ipad, &all), "Remove and Sign Out");
        let sharing = with_app(&ipad, "app_1");
        assert_eq!(sign_in_of(&sharing, &all), SignIn::SharesThis);
        assert!(removing(&sharing, &all).contains("It stays signed in to the board"));
    }

    /// A code works for its ten minutes; the fixture's refusal changes nothing and says core's words.
    #[test]
    fn a_pairing_code_lasts_ten_minutes() {
        let mut f = FixtureAccount::default();
        f.make_pairing(1000.).unwrap();
        let p = f.pairing.clone().unwrap().unwrap();
        assert!(p.link.starts_with("pointman://pair?") && p.link.contains(&p.code));
        assert_eq!((p.left(1000.), p.left(1599.5), p.left(1600.)), (Some(600), Some(1), None));
        f.refuse = Some("not now".into());
        assert_eq!(f.make_pairing(1000.), Err(format!("{PAIR_REFUSED}: not now")));
        assert_eq!(f.pairings_made, 1);
    }

    /// Sign Out on another app takes it off the list; this app's isn't Sign Out's (that's Sign Out of This Mac).
    #[test]
    fn signing_out_another_app() {
        let apps = crate::settings_fixture::apps();
        let mut f = FixtureAccount::default();
        let other = apps.iter().find(|a| !a.current).expect("another app").id.clone();
        let this = apps.iter().find(|a| a.current).expect("this app").id.clone();
        f.sign_out_app(&apps, &other).unwrap();
        assert!(f.apps(apps.clone()).iter().all(|a| a.id != other));
        assert!(f.sign_out_app(&apps, &this).is_err());
    }
}
