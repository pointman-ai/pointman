//! Signing Next in to `[board] url` as James (VEL-44), with a pairing link from his current app: Settings › Pair a
//! device gives `pointman://pair?url=<board>&code=<one-time code>` (core's people.py; the SwiftUI app's PairingLink),
//! and Next trades the code for its own app token, as a new device does (Pairing.redeem: CreateApp with no token). The
//! token is kept in Next's own Keychain item ([`TOKEN_SERVICE`], account the board's host) and read from it at launch.
//! No SwiftUI app Keychain item is ever read or written; a link that carries a token (`mb pair`'s) is refused, and so
//! is a link for another board than the setting's.
//!
//! This Mac's name, its Keychain and the network are behind [`Here`] ([`ThisMac`] in the app), so a test signs in to a
//! stand-in core and keeps its token in memory.

pub use pointman_client::Client;
use serde_json::{Value, json};

use crate::board::{self, TOKEN_SERVICE};
use crate::test_board::{self, host};
use crate::Launch;

/// The link's schemes, as the current app takes them (AppModel.schemes; core's are `pointman://`).
const SCHEMES: &[&str] = &["pointman", "messageboard", "dailies", "pointman-dev", "messageboard-dev", "dailies-dev"];

/// Where a link comes from, as the sign-in sheet says it.
pub const WHERE: &str = "In Pointman on another device: Settings › Pair a device, then copy the link";

/// What core's refusal says when it says nothing of its own (the SwiftUI app's words).
const NOT_TAKEN: &str = "The board didn't take that code. Ask for a new one.";

/// A pairing link Next can sign in with: a one-time code for the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// the board's address, as the link gives it
    pub url: String,
    /// the one-time code (core's CreatePairing)
    pub code: String,
}

/// `[board] url`'s host when Next may sign in to it and open it: https, or http to this Mac only (a stand-in core).
/// Err: why not, in words to show.
pub fn address(url: &str) -> Result<String, String> {
    let Some(h) = host(url) else { return Err(format!("{} isn't a board's address (https://…)", url.trim())) };
    let local = matches!(h.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    if !url.trim().starts_with("https://") && !local {
        return Err(format!("{h} needs https: only a stand-in on this Mac may be http"));
    }
    Ok(h)
}

/// Reads a pairing link pasted from the current app, for `board` (`[board] url`). Err: why it won't do, in words to
/// show: not a pairing link, one that carries a token (`mb pair`'s), one with no code, or one for another board.
pub fn parse(link: &str, board: &str) -> Result<Link, String> {
    let not_one = || format!("That isn't a pairing link. {WHERE}.");
    let link = link.trim();
    let (scheme, rest) = link.split_once("://").ok_or_else(not_one)?;
    if !SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
        return Err(not_one());
    }
    let (place, query) = rest.split_once('?').ok_or_else(not_one)?;
    if !place.trim_end_matches('/').eq_ignore_ascii_case("pair") {
        return Err(not_one());
    }
    // the first of each name, as the app reads them
    let mut q: Vec<(String, String)> = vec![];
    for pair in query.split('#').next().unwrap_or_default().split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (unescape(k).ok_or_else(not_one)?, unescape(v).ok_or_else(not_one)?);
        if !q.iter().any(|(had, _)| *had == k) {
            q.push((k, v));
        }
    }
    let get = |k: &str| q.iter().find(|(had, _)| had == k).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
    if get("token").is_some() {
        return Err(format!("That link carries a token (mb pair's): Next signs in with a one-time code only. {WHERE}."));
    }
    let url = get("url").ok_or_else(not_one)?;
    let Some(code) = get("code") else { return Err(format!("That link has no code. {WHERE}.")) };
    if code.len() > 100 || code.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(not_one());
    }
    let theirs = host(&url).ok_or_else(not_one)?;
    let ours = address(board)?;
    if theirs != ours {
        return Err(format!("That link is for {theirs}: Next signs in to {ours} ([board] url in its settings file)."));
    }
    Ok(Link { url, code })
}

/// `%41` as `A`; None: a bad escape, or not UTF-8.
fn unescape(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What signing in needs from this Mac: its name, a client for core, and its Keychain to keep the token in. The app's
/// is [`ThisMac`]; a test's is a stand-in, so no test reads or writes the real Keychain or reaches a board but its own.
pub trait Here: Send + Sync {
    /// this Mac's name (System Settings › Sharing); None: it has none
    fn name(&self) -> Option<String>;
    /// a client for core at `url` with `token`
    fn client(&self, url: &str, token: &str) -> Client;
    /// keeps `value` as the generic password `service`, `account`. Err: why it couldn't, in words to show
    fn set_password(&self, service: &str, account: &str, value: &str) -> Result<(), String>;
}

/// This Mac: its name, the network and its Keychain.
pub struct ThisMac;

impl Here for ThisMac {
    fn name(&self) -> Option<String> {
        next_device::computer_name()
    }

    fn client(&self, url: &str, token: &str) -> Client {
        Client::new(url, token)
    }

    fn set_password(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
        next_device::set_keychain_item(service, account, value.as_bytes())
            .map_err(|e| format!("Signed in, but the token couldn't be kept in the Keychain: {e}"))
    }
}

/// What Next is called in Settings › Account & devices: this Mac's name and "(Pointman Next)".
pub fn app_name(here: &dyn Here) -> String {
    format!("{} (Pointman Next)", here.name().unwrap_or_else(|| "Mac".into()))
}

/// Trades `link`'s code at `board` (`[board] url`) for Next's own app token, with no token of its own (CreateApp), and
/// keeps it in [`TOKEN_SERVICE`] under the board's host. Blocking: the app runs it off the main thread. Err: core's
/// refusal in its own words (or why it couldn't ask, or keep it); nothing is kept then.
pub fn redeem(link: &Link, board: &str, here: &dyn Here) -> Result<(), String> {
    let account = address(board)?;
    if host(&link.url).as_deref() != Some(account.as_str()) {
        return Err(format!("That link isn't for {account}."));
    }
    let client = here.client(board.trim(), "");
    let req = json!({"app": {"name": app_name(here)}, "pairingCode": link.code});
    let made: Value = futures::executor::block_on(client.call("CreateApp", &req)).map_err(|e| match e {
        pointman_client::Error::Status { message, .. } if !message.trim().is_empty() => message,
        pointman_client::Error::Status { .. } => NOT_TAKEN.to_string(),
        e => e.to_string(),
    })?;
    let token = made["token"].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| NOT_TAKEN.to_string())?;
    here.set_password(TOKEN_SERVICE, &account, token)
}

/// The token kept for `board` ([`TOKEN_SERVICE`], account its host); None: Next isn't signed in to it.
pub fn token(board: &str, here: &dyn test_board::Here) -> Option<String> {
    let t = here.password(TOKEN_SERVICE, &address(board).ok()?)?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// `[board] url` at launch: the board signed in with its kept token, under `[board] writes`; with no token, the fixture
/// and `sign_in` (the app asks for a link); an address Next can't open, the fixture and why.
pub(crate) fn launch(url: &str, writes: Option<&str>, here: &dyn test_board::Here) -> Launch {
    let url = url.trim();
    let fixture = |status: String, sign_in: Option<String>| Launch { board: next_board::fixture(), status: Some(status), test_board: None, sign_in };
    let host = match address(url) {
        Ok(h) => h,
        Err(why) => return fixture(format!("Board: {why}"), None),
    };
    match token(url, here) {
        Some(t) => {
            let writes = board::writes(writes);
            let live = board::live(url, &t, &writes, here.refresh(TOKEN_SERVICE, &host));
            // VEL-140: core knows which device a call is from by the token that sent the device's key, so with every
            // write allowed this Mac's key goes for this sign-in, as it does for a POINTMAN_TOKEN (`open_from`)
            if writes == board::Writes::All {
                match here.device_key(next_device::SERVICE) {
                    Some(key) => live.register_device(key, &t, here.folder().join(crate::DEVICE_MARK)),
                    None => {
                        let why = next_device::Problem::NoEnclave.to_string();
                        *live.shared.device.lock().unwrap() = Some(next_board::DeviceState::Problem(why));
                    }
                }
            }
            board::launch(live, url, &writes)
        }
        None => fixture(format!("Not signed in to {host}"), Some(url.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use next_device::DeviceKey;
    use next_device::trust::MachineTrust;

    use super::*;
    use crate::LiveBoard;

    const BOARD: &str = "https://board.test";
    const CODE: &str = "Zx9-q_4hT2mVb8LcW1nR0sYk";

    fn link(url: &str, rest: &str) -> String {
        let escaped: String = url.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        format!("pointman://pair?url={escaped}{rest}")
    }

    #[test]
    fn a_code_link_for_the_board_is_read() {
        // core's own (people.py: the url escaped, then the code)
        assert_eq!(parse(&link(BOARD, &format!("&code={CODE}")), BOARD), Ok(Link { url: BOARD.into(), code: CODE.into() }));
        // pasted with spaces and a newline, its address with a path and another case, the board's with a slash
        let l = format!("  {}\n", link("https://Board.Test/", &format!("&code={CODE}&name=Studio")));
        assert_eq!(parse(&l, "https://board.test/").map(|l| l.code), Ok(CODE.into()));
        // the app's other schemes, and an address left unescaped
        assert!(parse(&format!("dailies://pair?url=https://board.test&code={CODE}"), BOARD).is_ok());
        assert!(parse(&format!("messageboard://pair/?code={CODE}&url=https%3a%2f%2fboard.test"), BOARD).is_ok());
        // a stand-in on this Mac
        assert!(parse(&link("http://127.0.0.1:7777", &format!("&code={CODE}")), "http://127.0.0.1:7777").is_ok());
    }

    #[test]
    fn a_token_link_another_board_and_junk_are_refused() {
        // mb pair's, which carries a token: refused, a code with it or not
        for l in [link(BOARD, "&token=mb_tok"), link(BOARD, &format!("&code={CODE}&token=mb_tok")), link(BOARD, &format!("&token=mb_tok&code={CODE}"))] {
            let err = parse(&l, BOARD).unwrap_err();
            assert!(err.contains("carries a token") && !err.contains("mb_tok"), "{l}: {err}");
        }
        // another board's
        for other in ["https://other.test", "https://board.test.evil", "https://x.board.test", "http://127.0.0.1:7777"] {
            let err = parse(&link(other, &format!("&code={CODE}")), BOARD).unwrap_err();
            assert!(err.starts_with("That link is for ") && err.contains("Next signs in to board.test"), "{other}: {err}");
        }
        // no code
        assert!(parse(&link(BOARD, ""), BOARD).unwrap_err().contains("no code"));
        assert!(parse(&link(BOARD, "&code="), BOARD).unwrap_err().contains("no code"));
        // junk
        for junk in [
            "",
            "   ",
            "hello",
            BOARD,
            CODE,
            "pointman://pair",
            "pointman://open?url=https%3A%2F%2Fboard.test&code=Zx9q4hT2mVb8",
            "https://pair?url=https%3A%2F%2Fboard.test&code=Zx9q4hT2mVb8",
            "pointman://pair?code=Zx9q4hT2mVb8",
            "pointman://pair?url=board.test&code=Zx9q4hT2mVb8",
            "pointman://pair?url=https%3A%2F%2Fboard.test&code=Zx9q%ZZ",
            "pointman://pair?url=https%3A%2F%2Fboard.test&code=two%20words",
        ] {
            let err = parse(junk, BOARD).unwrap_err();
            assert!(err.contains("isn't a pairing link") && err.contains("Settings › Pair a device"), "{junk:?}: {err}");
        }
        // a setting Next can't sign in to: said so, whatever the link
        assert!(parse(&link("http://board.test", &format!("&code={CODE}")), "http://board.test").unwrap_err().contains("needs https"));
    }

    /// What a stand-in core was sent: each request's line, its headers (names lowercased) and its body.
    type Seen = Arc<Mutex<Vec<(String, Vec<(String, String)>, Value)>>>;

    /// A stand-in core that keeps each request's line, headers and body, and answers `answer`.
    fn core(status: u16, answer: Value) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen: Seen = Arc::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let (mut buf, mut chunk) = (vec![], [0u8; 4096]);
                let (head, mut body) = loop {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break (String::new(), vec![]);
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let mut lines = head.lines();
                let line = lines.next().unwrap_or_default().to_string();
                let headers: Vec<(String, String)> =
                    lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).collect();
                let want: usize = headers.iter().find(|(k, _)| k == "content-length").map_or(0, |(_, v)| v.parse().unwrap_or(0));
                while body.len() < want {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                log.lock().unwrap().push((line, headers, serde_json::from_slice(&body).unwrap_or(Value::Null)));
                let out = answer.to_string();
                let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        (url, seen)
    }

    /// A stand-in Mac for signing in: its name as a test says, its Keychain in memory, every client a stand-in core's.
    #[derive(Default)]
    struct Pairing {
        name: Option<String>,
        kept: Mutex<Vec<(String, String, String)>>,
        refuse_keep: bool,
    }

    impl Here for Pairing {
        fn name(&self) -> Option<String> {
            self.name.clone()
        }
        fn client(&self, url: &str, token: &str) -> Client {
            assert!(url.starts_with("http://127.0.0.1:"), "a test would have reached {url}");
            Client::new(url, token)
        }
        fn set_password(&self, service: &str, account: &str, value: &str) -> Result<(), String> {
            if self.refuse_keep {
                return Err("Signed in, but the token couldn't be kept in the Keychain".into());
            }
            self.kept.lock().unwrap().push((service.into(), account.into(), value.into()));
            Ok(())
        }
    }

    #[test]
    fn redeem_sends_createapp_with_the_code_and_no_token_and_keeps_the_token_under_the_boards_host() {
        let (url, seen) = core(201, json!({"app": {"id": "app_7", "name": "Studio (Pointman Next)"}, "token": "tok_next", "member": {"handle": "james"}}));
        let here = Pairing { name: Some("Studio".into()), ..Default::default() };
        let l = parse(&link(&url, &format!("&code={CODE}")), &url).unwrap();
        assert_eq!(redeem(&l, &url, &here), Ok(()));
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "one call: {seen:?}");
        let (line, headers, body) = &seen[0];
        assert_eq!(line, "POST /v1/me/apps HTTP/1.1", "CreateApp");
        assert_eq!(body, &json!({"app": {"name": "Studio (Pointman Next)"}, "pairingCode": CODE}), "exactly the code and Next's name");
        let auth: Vec<&str> = headers.iter().filter(|(k, _)| k == "authorization").map(|(_, v)| v.as_str()).collect();
        assert!(auth.iter().all(|a| a.trim_start_matches("Bearer").trim().is_empty()), "no token: {auth:?}");
        assert_eq!(*here.kept.lock().unwrap(), vec![(TOKEN_SERVICE.to_string(), "127.0.0.1".to_string(), "tok_next".to_string())]);
        assert_eq!(TOKEN_SERVICE, "ai.aurelio.pointman.next.board", "Next's own item, never the SwiftUI app's");
        // no name for this Mac: "Mac"
        assert_eq!(app_name(&Pairing::default()), "Mac (Pointman Next)");
    }

    #[test]
    fn redeem_refused_says_cores_words_and_keeps_nothing() {
        let said = "that pairing code isn't valid (used, expired, or mistyped): make a new one";
        let (url, seen) = core(400, json!({"error": {"code": "invalid_code", "message": said}}));
        let here = Pairing::default();
        let l = parse(&link(&url, &format!("&code={CODE}")), &url).unwrap();
        assert_eq!(redeem(&l, &url, &here), Err(said.to_string()));
        assert!(here.kept.lock().unwrap().is_empty());
        assert_eq!(seen.lock().unwrap().len(), 1, "a refused write isn't sent again");
        // an answer with no token: refused, in the app's words
        let (url, _) = core(201, json!({"app": {"id": "app_7"}, "token": ""}));
        let l = parse(&link(&url, &format!("&code={CODE}")), &url).unwrap();
        assert_eq!(redeem(&l, &url, &here), Err(NOT_TAKEN.to_string()));
        assert!(here.kept.lock().unwrap().is_empty());
        // taken, but the Keychain wouldn't keep it: said so
        let (url, _) = core(201, json!({"token": "tok_next"}));
        let l = parse(&link(&url, &format!("&code={CODE}")), &url).unwrap();
        let here = Pairing { refuse_keep: true, ..Default::default() };
        assert!(redeem(&l, &url, &here).unwrap_err().contains("couldn't be kept in the Keychain"));
        // a link for another board than the one asked: nothing sent
        let (url, seen) = core(201, json!({"token": "tok_next"}));
        let l = Link { url: "https://other.test".into(), code: CODE.into() };
        assert!(redeem(&l, &url, &Pairing::default()).is_err());
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(seen.lock().unwrap().is_empty());
    }

    /// A stand-in Mac at launch: its environment and Keychain as a test says; every board a stand-in core's.
    #[derive(Default)]
    struct Mac {
        vars: HashMap<String, String>,
        passwords: HashMap<(String, String), String>,
        asked: Mutex<Vec<String>>,
        /// its device key; None: no Secure Enclave
        key: Option<DeviceKey>,
    }

    impl Mac {
        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl test_board::Here for Mac {
        fn board(&self, url: &str, token: &str) -> LiveBoard {
            self.asked.lock().unwrap().push(format!("open {url}"));
            assert!(url.starts_with("http://127.0.0.1:"), "a test would have opened {url}");
            LiveBoard::open(url, token)
        }
        fn var(&self, name: &str) -> Option<String> {
            self.asked.lock().unwrap().push(format!("var {name}"));
            self.vars.get(name).cloned()
        }
        fn password(&self, service: &str, account: &str) -> Option<String> {
            self.asked.lock().unwrap().push(format!("keychain {service} {account}"));
            self.passwords.get(&(service.to_string(), account.to_string())).cloned()
        }
        fn device_key(&self, service: &str) -> Option<DeviceKey> {
            self.asked.lock().unwrap().push(format!("device key {service}"));
            self.key.clone()
        }
        fn trust(&self, service: &str) -> MachineTrust {
            self.asked.lock().unwrap().push(format!("trust {service}"));
            MachineTrust::in_memory()
        }
        fn folder(&self) -> PathBuf {
            std::env::temp_dir().join(format!("next-live-sign-in-{}", std::process::id()))
        }
    }

    fn address_of(l: &Launch) -> Option<String> {
        l.board.borrow().web_url("/v1")
    }

    /// `[board] url` comes first: with its token, that board (read-only unless `[board] writes` names a thread); with
    /// none, the fixture and a sign-in; never `[test_board]` nor POINTMAN_SERVER/TOKEN while it's set.
    #[test]
    fn launch_opens_the_board_with_its_kept_token_else_the_fixture_and_a_sign_in() {
        let (url, _) = core(200, json!({}));
        let (decoy, decoy_seen) = core(200, json!({}));
        let others = |m: Mac| -> Mac {
            let mut m = m;
            m.vars.insert("POINTMAN_SERVER".into(), decoy.clone());
            m.vars.insert("POINTMAN_TOKEN".into(), "tok_env".into());
            m.vars.insert(test_board::TOKEN_VAR.into(), "tok_test".into());
            m
        };

        // its token kept: the board, read-only
        let mut m = others(Mac::default());
        m.passwords.insert((TOKEN_SERVICE.into(), "127.0.0.1".into()), " tok_next\n".into());
        let l = crate::open_with(Some(&format!(" {url} ")), None, Some(&decoy), &m);
        assert_eq!(address_of(&l), Some(format!("{url}/v1")), "the board");
        assert_eq!((l.status.as_deref(), l.sign_in.as_deref(), l.test_board.as_ref()), (Some("Read-only: 127.0.0.1"), None, None));
        assert_eq!(m.asked(), vec![format!("keychain {TOKEN_SERVICE} 127.0.0.1")], "its own item alone; no var, no test board");
        drop(l);
        // and with a writes thread
        let l = crate::open_with(Some(&url), Some("thr_42"), None, &m);
        assert_eq!(l.status.as_deref(), Some("Writes only in thr_42: 127.0.0.1"));
        drop(l);

        // no token: the fixture, and the sign-in for the board
        let m = others(Mac::default());
        let l = crate::open_with(Some(BOARD), Some("thr_42"), Some(&decoy), &m);
        assert_eq!(address_of(&l), address_of(&Launch { board: next_board::fixture(), status: None, test_board: None, sign_in: None }));
        assert_eq!(l.sign_in.as_deref(), Some(BOARD));
        assert_eq!(l.status.as_deref(), Some("Not signed in to board.test"));
        assert_eq!(m.asked(), vec![format!("keychain {TOKEN_SERVICE} board.test")]);
        // an empty item is none
        let mut m = Mac::default();
        m.passwords.insert((TOKEN_SERVICE.into(), "board.test".into()), " \n".into());
        assert_eq!(crate::open_with(Some(BOARD), None, None, &m).sign_in.as_deref(), Some(BOARD));

        // an address Next can't open: the fixture and why, no sign-in, nothing read
        for bad in ["board.test", "http://board.test"] {
            let m = others(Mac::default());
            let l = crate::open_with(Some(bad), None, Some(&decoy), &m);
            assert!(l.sign_in.is_none() && l.status.as_deref().is_some_and(|s| s.starts_with("Board: ")), "{bad}: {:?}", l.status);
            assert!(m.asked().is_empty(), "{bad}: {:?}", m.asked());
        }

        // not set (or blank): as before, the test board's way
        let m = Mac::default();
        let l = crate::open_with(Some("  "), None, None, &m);
        assert!(l.sign_in.is_none() && l.status.is_none());
        assert_eq!(m.asked(), vec!["var POINTMAN_SERVER".to_string(), "var POINTMAN_TOKEN".into()]);

        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(decoy_seen.lock().unwrap().is_empty(), "with [board] set, nothing else is asked anything");
    }

    /// VEL-140: with every write allowed, this Mac's key goes to core for the sign-in Next has (CreateDevice with its
    /// token), so core names a device for its calls; read-only or writing to one thread, no key is asked for or sent;
    /// a Mac with no Secure Enclave sends none and says why.
    #[test]
    fn launch_with_every_write_sends_this_macs_key_for_its_sign_in() {
        let (url, seen) = core(200, json!({"device": {"fingerprint": "AAAA-BBBB-CCCC-DDDD"}}));
        let sent = |seen: &Seen| -> Vec<(String, Vec<(String, String)>, Value)> {
            seen.lock().unwrap().iter().filter(|(line, _, _)| line.starts_with("POST /v1/me/devices")).cloned().collect()
        };
        let key = DeviceKey::new(Arc::new(next_device::stand_in::StandIn::new()));
        let mut m = Mac { key: Some(key.clone()), ..Default::default() };
        m.passwords.insert((TOKEN_SERVICE.into(), "127.0.0.1".into()), "tok_next".into());

        for writes in [None, Some("thr_42")] {
            drop(crate::open_with(Some(&url), writes, None, &m));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!m.asked().iter().any(|a| a.starts_with("device key")), "{:?}", m.asked());
        assert!(sent(&seen).is_empty(), "no key sent read-only or for one thread");

        let l = crate::open_with(Some(&url), Some("all"), None, &m);
        assert!(m.asked().contains(&format!("device key {}", next_device::SERVICE)), "Next's own key, never the Mac app's");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while sent(&seen).is_empty() {
            assert!(std::time::Instant::now() < end, "timed out waiting for CreateDevice");
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let (_, headers, body) = sent(&seen).remove(0);
        assert_eq!(body["device"]["key"], json!(key.public_key().unwrap()));
        assert_eq!(body["device"]["kind"], json!("KIND_DESKTOP"));
        assert!(headers.iter().any(|(k, v)| k == "authorization" && v.ends_with("tok_next")), "with the token Next has: {headers:?}");
        drop(l);

        // no Secure Enclave: nothing sent, and the board says why
        let before = sent(&seen).len();
        let mut m = Mac::default();
        m.passwords.insert((TOKEN_SERVICE.into(), "127.0.0.1".into()), "tok_next".into());
        let l = crate::open_with(Some(&url), Some("all"), None, &m);
        assert!(matches!(l.board.borrow().device_state(), Some(next_board::DeviceState::Problem(_))));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(sent(&seen).len(), before);
    }
}
