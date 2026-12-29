//! A test board (VEL-44): the board Next is pointed at to be checked against a real core, never James's real one.
//!
//! What it keeps is its own: its device key, the machines it trusts and its token sit in Keychain items of their own
//! ([`DEVICE_SERVICE`], [`TRUST_SERVICE`], [`TOKEN_SERVICE`]), never the app's (`…device-key.next`) or the SwiftUI app's,
//! and its "device registered" mark sits beside the app's, under its own name. [`allowed`] refuses James's real board
//! (and anything not https, but a stand-in on this Mac), so nothing on a test board's path can write to it.

use std::path::PathBuf;

use next_device::DeviceKey;
use next_device::trust::MachineTrust;

use crate::LiveBoard;

/// James's real board: never a test board, whatever the setting says.
pub const REAL_BOARDS: &[&str] = &["james.pointman.network"];

/// The test board's own Keychain items: its device key, the machines it trusts, its token (account: the board's
/// address).
pub const DEVICE_SERVICE: &str = "ai.aurelio.pointman.device-key.next.test";
pub const TRUST_SERVICE: &str = "ai.aurelio.pointman.trusted-machines.next.test";
pub const TOKEN_SERVICE: &str = "ai.aurelio.pointman.next.test-board";

/// A board address's host, lowercased, without its port: "https://James.Pointman.Network:443/x" gives
/// "james.pointman.network". None: not an http(s) address.
pub fn host(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if authority.starts_with('[') {
        authority.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default().to_string()
    };
    let host = host.trim_end_matches('.').to_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Whether Next may open `url` as a test board. Never James's real board (nor a name under it); https, or http to
/// this Mac only (a stand-in core). Err: why not, in words to show.
pub fn allowed(url: &str) -> Result<(), String> {
    let Some(h) = host(url) else { return Err(format!("{url} isn't a board's address (https://…)")) };
    if REAL_BOARDS.iter().any(|r| h == *r || h.ends_with(&format!(".{r}"))) {
        return Err(format!("{h} is James's real board: a test board can never be it"));
    }
    let local = matches!(h.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    if url.trim().starts_with("http://") && !local {
        return Err(format!("{h} needs https: only a stand-in on this Mac may be http"));
    }
    Ok(())
}

/// Its token when it's set here, in place of the Keychain's.
pub const TOKEN_VAR: &str = "POINTMAN_TEST_TOKEN";

/// Set: the test board opens with no device key, so nothing is read from or kept in the Keychain (a soak on someone's
/// Mac, VEL-87). Terminals can't open then.
pub const NO_DEVICE_VAR: &str = "POINTMAN_TEST_NO_DEVICE";
/// Its "device registered" mark, beside the app's (`device-registered`) in the app's folder.
pub const MARK: &str = "device-registered-test";

/// What a board is opened with: this Mac's environment, Keychain and folder, and the network, in the app ([`ThisMac`]);
/// a stand-in in tests, so no test reads the real Keychain or opens a board but its own stand-in core.
pub trait Here {
    /// the live board at `url` with `token`
    fn board(&self, url: &str, token: &str) -> LiveBoard;
    /// an environment variable, when it's set and not empty
    fn var(&self, name: &str) -> Option<String>;
    /// a generic password's words, from the Keychain item `service` and `account`
    fn password(&self, service: &str, account: &str) -> Option<String>;
    /// the Secure Enclave's key whose handle is kept under `service`; None: this Mac has no enclave
    fn device_key(&self, service: &str) -> Option<DeviceKey>;
    /// the machine keys the person confirmed, kept under `service`
    fn trust(&self, service: &str) -> MachineTrust;
    /// the app's folder, where its device marks are kept
    fn folder(&self) -> PathBuf;
    /// the workspace that folder is for, when it isn't this Mac's first (places.rs)
    fn workspace(&self) -> Option<String> {
        None
    }
    /// where a board's client gets its token again when core refuses it (VEL-87): the Keychain item `service`,
    /// `account`, read again then; None: nowhere (a stand-in's, unless it says)
    fn refresh(&self, _service: &str, _account: &str) -> Option<pointman_client::Refresh> {
        None
    }
}

/// This Mac: the app's environment, its Keychain and the app's folder (places.rs: `~/Library/Application Support/Pointman Next`
/// once the launch names it).
pub struct ThisMac;

impl Here for ThisMac {
    fn board(&self, url: &str, token: &str) -> LiveBoard {
        LiveBoard::open(url, token)
    }

    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.trim().is_empty())
    }

    fn password(&self, service: &str, account: &str) -> Option<String> {
        let data = next_device::keychain_item(service, account).ok().flatten()?;
        String::from_utf8(data).ok()
    }

    fn device_key(&self, service: &str) -> Option<DeviceKey> {
        DeviceKey::this_mac_in(service)
    }

    fn trust(&self, service: &str) -> MachineTrust {
        MachineTrust::keychain_in(service)
    }

    fn folder(&self) -> PathBuf {
        crate::places::folder()
    }

    fn workspace(&self) -> Option<String> {
        crate::places::board()
    }

    fn refresh(&self, service: &str, account: &str) -> Option<pointman_client::Refresh> {
        let (service, account) = (service.to_string(), account.to_string());
        Some(std::sync::Arc::new(move || ThisMac.password(&service, &account)))
    }
}

/// Where a test board's token was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// [`TOKEN_VAR`]
    Env,
    /// the Keychain's [`TOKEN_SERVICE`] item, its account the board's host
    Keychain,
}

impl Source {
    /// As Settings says it.
    pub fn words(self) -> &'static str {
        match self {
            Source::Env => "Token from POINTMAN_TEST_TOKEN",
            Source::Keychain => "Token in the Keychain",
        }
    }
}

/// The test board's token: [`TOKEN_VAR`] when it's set, else the Keychain's [`TOKEN_SERVICE`] item for the board's
/// host. Never POINTMAN_TOKEN, and nothing at all for an address [`allowed`] refuses (so the real board's is never
/// asked for). None: there's none.
pub fn token(url: &str) -> Option<String> {
    token_in(url, &ThisMac).map(|(t, _)| t)
}

/// [`token`] from `here`, and where it was.
pub fn token_in(url: &str, here: &dyn Here) -> Option<(String, Source)> {
    allowed(url).ok()?;
    if let Some(t) = here.var(TOKEN_VAR) {
        return Some((t.trim().to_string(), Source::Env));
    }
    let t = here.password(TOKEN_SERVICE, &host(url)?)?;
    let t = t.trim();
    (!t.is_empty()).then(|| (t.to_string(), Source::Keychain))
}

/// The test board at `url` with `token`, once [`allowed`] says it may be: its device key ([`DEVICE_SERVICE`]), the
/// machines it trusts ([`TRUST_SERVICE`]) and its "device registered" mark ([`MARK`]) all its own, never the app's.
/// It doesn't attach to this Mac's node, which is the real board's. Err: why not, nothing opened or read.
pub fn open(url: &str, token: &str) -> Result<LiveBoard, String> {
    open_in(url, token, &ThisMac)
}

/// [`open`] with what `here` has.
pub fn open_in(url: &str, token: &str, here: &dyn Here) -> Result<LiveBoard, String> {
    allowed(url)?;
    let board = here.board(url.trim(), token).with_trust(here.trust(TRUST_SERVICE));
    let key = if here.var(NO_DEVICE_VAR).is_some() { None } else { here.device_key(DEVICE_SERVICE) };
    match key {
        Some(key) => board.register_device(key, token, here.folder().join(MARK)),
        None => *board.shared.device.lock().unwrap() = Some(next_board::DeviceState::Problem(next_device::Problem::NoEnclave.to_string())),
    }
    Ok(board)
}

/// How the test board went at launch, for Settings' row: never its token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// its host; the setting as written when it isn't an address
    pub host: String,
    /// where its token was found; None: nowhere (or not looked for: the address was refused)
    pub token: Option<Source>,
    /// why it isn't open (the fixture is, in its place); None: it's open
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_james_real_board() {
        for real in [
            "https://james.pointman.network",
            "https://James.Pointman.Network/",
            "https://james.pointman.network:443/v1/me",
            "https://james.pointman.network./",
            "https://x@james.pointman.network",
            "https://api.james.pointman.network",
        ] {
            assert!(allowed(real).unwrap_err().contains("James's real board"), "{real}");
        }
        assert!(allowed("https://test.pointman.network").is_ok());
        assert!(allowed("https://james-test.pointman.network").is_ok(), "another name, not under it");
        assert!(allowed("http://127.0.0.1:7777").is_ok(), "a stand-in on this Mac");
        assert!(allowed("http://test.pointman.network").unwrap_err().contains("https"));
        assert!(allowed("james.pointman.network").is_err(), "not an address");
        assert!(allowed("").is_err());
    }

    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use base64::Engine;
    use next_board::SharedBoard;
    use next_device::stand_in::{self, StandIn};
    use serde_json::json;

    use crate::{Launch, open_from};

    /// A stand-in Mac: its environment and Keychain as a test says, its enclave a software key, every board it's asked
    /// to open a stand-in core's. Everything it was asked for is kept, in order.
    #[derive(Default)]
    struct Mac {
        vars: HashMap<String, String>,
        passwords: HashMap<(String, String), String>,
        enclave: bool,
        folder: PathBuf,
        asked: Mutex<Vec<String>>,
    }

    impl Mac {
        fn new(name: &str) -> Mac {
            let folder = std::env::temp_dir().join(format!("next-live-test-board-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            Mac { folder, ..Default::default() }
        }
        fn var(mut self, name: &str, value: &str) -> Mac {
            self.vars.insert(name.into(), value.into());
            self
        }
        fn password(mut self, service: &str, account: &str, value: &str) -> Mac {
            self.passwords.insert((service.into(), account.into()), value.into());
            self
        }
        fn enclave(mut self) -> Mac {
            self.enclave = true;
            self
        }
        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
        fn ask(&self, what: String) {
            self.asked.lock().unwrap().push(what);
        }
    }

    impl Here for Mac {
        fn board(&self, url: &str, token: &str) -> LiveBoard {
            self.ask(format!("open {url}"));
            // a stand-in core's alone: a check that let another through fails here, before anything is sent
            assert!(url.starts_with("http://127.0.0.1:"), "a test would have opened {url}");
            LiveBoard::open(url, token)
        }
        fn var(&self, name: &str) -> Option<String> {
            self.ask(format!("var {name}"));
            self.vars.get(name).cloned().filter(|v| !v.trim().is_empty())
        }
        fn password(&self, service: &str, account: &str) -> Option<String> {
            self.ask(format!("keychain {service} {account}"));
            self.passwords.get(&(service.to_string(), account.to_string())).cloned()
        }
        fn device_key(&self, service: &str) -> Option<DeviceKey> {
            self.ask(format!("device key {service}"));
            self.enclave.then(|| DeviceKey::new(Arc::new(StandIn::new())))
        }
        fn trust(&self, service: &str) -> MachineTrust {
            self.ask(format!("trust {service}"));
            MachineTrust::in_memory()
        }
        fn folder(&self) -> PathBuf {
            self.folder.clone()
        }
    }

    /// A stand-in core that takes a device's key as core does, and answers everything else with nothing.
    fn core() -> (String, stand_in::Seen) {
        stand_in::core(|method, path, req| match (method, path.split('?').next().unwrap()) {
            ("POST", "/v1/me/devices") => {
                let raw = base64::engine::general_purpose::STANDARD.decode(req["device"]["key"].as_str().unwrap_or_default()).unwrap_or_default();
                (201, json!({"device": {"id": "dev_9", "fingerprint": next_device::fingerprint(&raw), "state": "STATE_WAITING"}}))
            }
            _ => (200, json!({})),
        })
    }

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// where a board's paths go: the fixture's is pointman.ai, a live board's its address
    fn address(b: &SharedBoard) -> Option<String> {
        b.borrow().web_url("/v1")
    }

    fn fixture_address() -> Option<String> {
        address(&next_board::fixture())
    }

    const REAL: &[&str] = &[
        "https://james.pointman.network",
        "https://James.Pointman.Network/",
        "https://james.pointman.network:443/v1/me",
        "https://james.pointman.network./",
        "https://x@james.pointman.network",
        "https://api.james.pointman.network",
        " https://james.pointman.network ",
    ];

    /// Every way of naming the real board, wherever its address comes in: nothing is read, nothing opened, and the
    /// app opens the fixture saying why. A real board named by POINTMAN_SERVER, with every token set, changes nothing.
    #[test]
    fn the_real_board_is_refused_by_every_path() {
        let (decoy, decoy_seen) = core();
        for real in REAL {
            let mac = || {
                Mac::new("refused")
                    .enclave()
                    .var(TOKEN_VAR, "tok_test")
                    .var("POINTMAN_SERVER", &decoy)
                    .var("POINTMAN_TOKEN", "tok_real")
                    .password(TOKEN_SERVICE, "james.pointman.network", "tok_kept")
            };
            // the token
            let m = mac();
            assert_eq!(token_in(real, &m), None, "{real}");
            assert!(m.asked().is_empty(), "nothing read for it: {:?}", m.asked());
            // the board
            let m = mac();
            let err = open_in(real, "tok_test", &m).err().unwrap_or_else(|| panic!("{real} opened"));
            assert!(err.contains("James's real board"), "{real}: {err}");
            assert!(m.asked().is_empty(), "no item read, nothing opened: {:?}", m.asked());
            // the setting, at launch
            let m = mac();
            let Launch { board, status, test_board, .. } = open_from(Some(real), &m);
            assert_eq!(address(&board), fixture_address(), "{real}: the fixture");
            let h = host(real).unwrap();
            assert!(h == "james.pointman.network" || h.ends_with(".james.pointman.network"), "{h}");
            assert_eq!(status, Some(format!("Test board: {h} is James's real board: a test board can never be it")), "{real}");
            let facts = test_board.unwrap();
            assert_eq!((facts.host, facts.token), (h, None), "{real}");
            assert!(facts.problem.unwrap().contains("James's real board"));
            assert!(m.asked().is_empty(), "not POINTMAN_SERVER nor any token, nor a Keychain item: {:?}", m.asked());
        }
        std::thread::sleep(Duration::from_millis(300));
        assert!(decoy_seen.lock().unwrap().is_empty(), "POINTMAN_SERVER's board was never asked anything");
    }

    #[test]
    fn its_token_is_its_own_var_then_its_keychain_item_never_pointman_token() {
        const URL: &str = "https://test.pointman.network:8443/";
        // none of its own: POINTMAN_TOKEN isn't one
        let m = Mac::new("token").var("POINTMAN_TOKEN", "tok_real").password(TOKEN_SERVICE, "james.pointman.network", "tok_kept");
        assert_eq!(token_in(URL, &m), None);
        assert_eq!(m.asked(), vec![format!("var {TOKEN_VAR}"), format!("keychain {TOKEN_SERVICE} test.pointman.network")], "its host is the account, never another's");
        // the Keychain's, for its host
        let m = Mac::new("token").password(TOKEN_SERVICE, "test.pointman.network", " tok_kept\n");
        assert_eq!(token_in(URL, &m), Some(("tok_kept".into(), Source::Keychain)));
        // its own var first, and then the Keychain isn't asked
        let m = Mac::new("token").var(TOKEN_VAR, "tok_env").password(TOKEN_SERVICE, "test.pointman.network", "tok_kept");
        assert_eq!(token_in(URL, &m), Some(("tok_env".into(), Source::Env)));
        assert_eq!(m.asked(), vec![format!("var {TOKEN_VAR}")]);
        // an empty var or item is none
        let m = Mac::new("token").var(TOKEN_VAR, " ").password(TOKEN_SERVICE, "test.pointman.network", "\n");
        assert_eq!(token_in(URL, &m), None);
        // a stand-in on this Mac: its account is its address
        let m = Mac::new("token").password(TOKEN_SERVICE, "127.0.0.1", "tok_local");
        assert_eq!(token_in("http://127.0.0.1:7777", &m), Some(("tok_local".into(), Source::Keychain)));
        assert_eq!(Source::Keychain.words(), "Token in the Keychain");
        assert_eq!(Source::Env.words(), "Token from POINTMAN_TEST_TOKEN");
    }

    /// Open, it's a device of its own: its key, the machines it trusts and its mark, never the app's.
    #[test]
    fn open_uses_its_own_keychain_items_and_mark() {
        let (url, seen) = core();
        let m = Mac::new("open").enclave();
        let b = open_in(&url, "tok_test", &m).unwrap();
        assert_eq!(b.address, url);
        assert_eq!(
            m.asked(),
            vec![format!("open {url}"), format!("trust {TRUST_SERVICE}"), format!("var {NO_DEVICE_VAR}"), format!("device key {DEVICE_SERVICE}")]
        );
        let mark = m.folder.join("device-registered-test");
        wait_for("its mark", || mark.exists());
        assert!(!m.folder.join("device-registered").exists(), "the app's mark is the app's");
        assert!(std::fs::read_to_string(&mark).unwrap().ends_with(" desktop"));
        assert!(seen.lock().unwrap().iter().any(|(method, path, _)| method == "POST" && path == "/v1/me/devices"), "its key, told to its core");
        // no enclave: no device, said so, nothing kept
        let m = Mac::new("open-no-enclave");
        let b = open_in(&url, "tok_test", &m).unwrap();
        assert_eq!(b.shared.device.lock().unwrap().clone(), Some(next_board::DeviceState::Problem(next_device::Problem::NoEnclave.to_string())));
        assert!(!m.folder.exists());
        // POINTMAN_TEST_NO_DEVICE (a soak on someone's Mac, VEL-87): the Keychain's device key never asked for
        let m = Mac::new("open-no-device").enclave().var(NO_DEVICE_VAR, "1");
        let b = open_in(&url, "tok_test", &m).unwrap();
        assert!(!m.asked().iter().any(|a| a.starts_with("device key")), "{:?}", m.asked());
        assert!(matches!(b.shared.device.lock().unwrap().clone(), Some(next_board::DeviceState::Problem(_))));
        assert!(!m.folder.exists());
        // not an address, or http to another machine: refused before anything
        for bad in ["test.pointman.network", "http://test.pointman.network", ""] {
            let m = Mac::new("open-bad");
            assert!(open_in(bad, "tok_test", &m).is_err(), "{bad}");
            assert!(m.asked().is_empty(), "{bad}: {:?}", m.asked());
        }
    }

    /// Launch: no test board (as always), a test board and its token, or the fixture and why not.
    #[test]
    fn launch_opens_the_test_board_or_the_fixture_and_never_the_real_board() {
        let (as_always, _) = core();
        let (decoy, decoy_seen) = core();
        let (url, _) = core();
        let real_env = |m: Mac| m.var("POINTMAN_SERVER", &decoy).var("POINTMAN_TOKEN", "tok_real");

        // unset: as always
        let m = Mac::new("launch-none");
        let l = open_from(None, &m);
        assert_eq!((address(&l.board), l.status, l.test_board), (fixture_address(), None, None), "nothing known: the fixture");
        let m = Mac::new("launch-env").var("POINTMAN_SERVER", &as_always).var("POINTMAN_TOKEN", "tok_real");
        let l = open_from(Some("  "), &m);
        assert_eq!(address(&l.board), Some(format!("{as_always}/v1")), "POINTMAN_SERVER's, as always");
        assert!(l.status.is_none() && l.test_board.is_none());
        assert_eq!(m.asked(), vec!["var POINTMAN_SERVER".to_string(), "var POINTMAN_TOKEN".into(), format!("open {as_always}"), format!("device key {}", next_device::SERVICE)],
                   "the app's own device key; its trust read as it always is, when it's needed");
        drop(l);

        // set, with its token: the test board, POINTMAN_SERVER never read
        let m = real_env(Mac::new("launch-test")).password(TOKEN_SERVICE, "127.0.0.1", "tok_test");
        let l = open_from(Some(&url), &m);
        assert_eq!(address(&l.board), Some(format!("{url}/v1")));
        assert_eq!(l.status.as_deref(), Some("Test board: 127.0.0.1"));
        assert_eq!(l.test_board, Some(Facts { host: "127.0.0.1".into(), token: Some(Source::Keychain), problem: None }));
        let asked = m.asked();
        assert!(!asked.iter().any(|a| a.contains("POINTMAN_SERVER") || a.contains("POINTMAN_TOKEN")), "{asked:?}");
        assert!(asked.contains(&format!("open {url}")) && asked.contains(&format!("trust {TRUST_SERVICE}")) && asked.contains(&format!("device key {DEVICE_SERVICE}")), "{asked:?}");
        drop(l);

        // set, no token of its own: the fixture, and why; POINTMAN_TOKEN is no stand-in for it
        let m = real_env(Mac::new("launch-no-token"));
        let l = open_from(Some(&url), &m);
        assert_eq!(address(&l.board), fixture_address());
        let status = l.status.unwrap();
        assert_eq!(status, format!("Test board: no token for 127.0.0.1: the Keychain's {TOKEN_SERVICE} item (account 127.0.0.1), or {TOKEN_VAR}"));
        assert_eq!(l.test_board.as_ref().map(|f| (f.host.as_str(), f.token, f.problem.is_some())), Some(("127.0.0.1", None, true)));
        assert!(!m.asked().iter().any(|a| a.starts_with("open") || a.contains("POINTMAN_SERVER") || a.contains("POINTMAN_TOKEN")), "{:?}", m.asked());

        // refused: the fixture, and why
        let m = real_env(Mac::new("launch-refused")).var(TOKEN_VAR, "tok_test");
        let l = open_from(Some("http://test.pointman.network"), &m);
        assert_eq!(address(&l.board), fixture_address());
        assert_eq!(l.status.as_deref(), Some("Test board: test.pointman.network needs https: only a stand-in on this Mac may be http"));
        assert!(m.asked().is_empty(), "{:?}", m.asked());

        std::thread::sleep(Duration::from_millis(300));
        assert!(decoy_seen.lock().unwrap().is_empty(), "with a test board set, POINTMAN_SERVER's board is never asked anything");
    }

    #[test]
    fn its_keychain_items_are_its_own() {
        for s in [DEVICE_SERVICE, TRUST_SERVICE, TOKEN_SERVICE] {
            assert!(s.ends_with(".test") || s.ends_with(".test-board"), "{s}");
            assert_ne!(s, next_device::SERVICE);
            assert_ne!(s, next_device::trust::SERVICE);
        }
    }
}
