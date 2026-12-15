//! `pointman join '<link>'` (MB-1012): this machine's node joins a board on your Wi-Fi, from the link
//! `sudo pointman pair --machine` shows at the board's machine. Run as you, no sudo.
//!
//! 1. The link carries core's address on the Wi-Fi, a code and its key's pin: only https on your network is taken.
//! 2. The claim, over that key alone, says this node's name and its vault key; the board's machine shows them, and
//!    its person types the 4 digits this prints. Nothing is kept until then: a deny, the link running out, or Ctrl-C
//!    leaves this machine as it was.
//! 3. Allowed: agent.toml names the board, its token and the pin (0600), and the node starts as `pointman init`
//!    starts it. The board's machine has let it run agents there and open the secrets shared with it.
//!
//! This machine's own signing key is root's, so it isn't in the claim: `init` asks sudo to make it, as on any node,
//! and it's let in from one of your devices.

use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use pointman_client::pair::{self, Answer, ClaimBody};

use super::setup::{self, Machine, Places};
use crate::config;
use crate::pinned::Pin;

/// What a `pointman://pair` link for a machine says.
#[derive(Debug, PartialEq, Eq)]
pub struct Link {
    /// core's address on the Wi-Fi (https)
    pub url: String,
    /// its machine's `<name>.local`, when the link has it
    pub host: Option<String>,
    pub code: String,
    /// `sha256/…` of core's key
    pub pin: String,
}

/// The link `sudo pointman pair --machine` printed: a machine's (`kind=node`), to https on your network.
pub fn parse(link: &str) -> Result<Link> {
    let query =
        link.trim().strip_prefix("pointman://pair?").context("that isn't a pairing link (pointman://pair?…)")?;
    let field = |k: &str| {
        query.split('&').find_map(|kv| kv.split_once('=').filter(|(key, _)| *key == k).map(|(_, v)| unescape(v)))
    };
    if field("kind").as_deref() != Some("node") {
        bail!(
            "that link pairs a phone: on the board's machine, `{}` makes one for a machine",
            super::sudo_pointman("pair --machine")
        );
    }
    let (Some(url), Some(code), Some(pin)) = (field("url"), field("code"), field("pin")) else {
        bail!("the link is missing its address, code or pin: copy it whole");
    };
    let url = url.trim_end_matches('/').to_string();
    // the same rule a pinned client keeps on every connection
    Pin::new(&url, Some(&pin))?.context("the link's pin is empty")?;
    Ok(Link { url, host: field("host").filter(|h| !h.is_empty()), code, pin })
}

/// `%XX` escapes undone (what pair.rs's `link` escapes); an invalid one is kept as it is.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether this machine may join `l`: no node yet, or one on the same board. The same board with another key asks
/// first; a node on another board needs `--force`.
fn may_join(agent_toml: &Path, l: &Link, force: bool, ask: &mut dyn FnMut(&str) -> Option<String>) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(agent_toml) else { return Ok(()) };
    let Ok(board) = super::board_from(&text) else { return Ok(()) }; // no server or token: nothing to keep
    let theirs = Pin::new(&l.url, Some(&l.pin))?.context("the link's pin is empty")?;
    if !theirs.covers(&board.server) {
        if force {
            return Ok(());
        }
        bail!("this machine's node is on {}: `pointman join --force '<link>'` moves it to {}", board.server, l.url);
    }
    let kept = Pin::in_file(agent_toml).ok().flatten().map(|p| p.pin);
    if kept.as_deref().is_none_or(|k| k == l.pin) {
        return Ok(());
    }
    let asked = format!(
        "{} had another key when this machine joined it ({}); this link names {}. If the board's machine was set up \
         again, that's expected; if not, someone else may be answering at that address. Trust the new key? [y/N] ",
        l.url,
        kept.unwrap_or_default(),
        l.pin
    );
    match ask(&asked).as_deref().map(str::trim) {
        Some("y" | "Y" | "yes") => Ok(()),
        _ => bail!("not joined: {} keeps the key it had", agent_toml.display()),
    }
}

/// The claim, and the token once the board's machine allows it: every 2 seconds until then. With it, whether the
/// secrets shared with this machine stop opening here (it joined again with another vault key).
fn claimed(l: &Link, body: &ClaimBody, said: &mut dyn FnMut(&str), every: Duration) -> Result<(String, bool)> {
    let claim = pair::claim(&l.url, &l.pin, body).map_err(|e| anyhow!("{e}"))?;
    let at = l.host.as_deref().unwrap_or("the board's machine");
    let instead = if claim.replaces { ", in place of its node there now" } else { "" };
    said(&format!(
        "On {at}, type {} to let {} in{instead}. Waiting (Ctrl-C stops it, and nothing here changes)…",
        claim.r#match, body.name
    ));
    loop {
        match pair::poll(&claim).map_err(|e| anyhow!("{e}"))? {
            Answer::Pending => std::thread::sleep(every),
            Answer::Allowed { token, .. } => return Ok((token, claim.secrets_stop)),
            Answer::Denied(why) => {
                bail!("not joined: {}", if why.is_empty() { "denied at the board's machine" } else { &why })
            }
            Answer::Expired => {
                bail!(
                    "not joined: the link ran out (10 minutes) or was used. `{}` there makes a new one",
                    super::sudo_pointman("pair --machine")
                )
            }
        }
    }
}

/// What `join` claims with. `--force` asks to replace this person's machine of that name (MB-1131), whatever this
/// machine's agent.toml says: one set up again from scratch has none. A name no machine has joins as a first join.
fn claim_body(l: &Link, name: &str, vault_key: String, force: bool) -> ClaimBody {
    ClaimBody { code: l.code.clone(), name: name.into(), vault_key: Some(vault_key), replace: force, ..Default::default() }
}

/// What a machine that joined again with a new vault key is told: never re-shared by itself.
fn secrets_stop_line(name: &str) -> String {
    format!(
        "Secrets shared with {name} before don't open here until they're shared again: `pointman secrets add <NAME>` \
         from a machine or app that has each one"
    )
}

/// `pointman join '<link>' [--node NAME] [--root FOLDER] [--force]`.
pub fn run(
    link: &str,
    node: Option<&str>,
    root: Option<&str>,
    force: bool,
    pin_device: &mut dyn FnMut(&str) -> bool,
) -> Result<()> {
    let l = parse(link)?;
    let p = Places::here();
    let mut m = setup::Real;
    may_join(&p.agent_toml, &l, force, &mut |q| m.ask(q))?;
    let name = match node {
        Some(n) => setup::node_name(n)?,
        None => config::short_hostname()
            .and_then(|h| setup::node_name(&h).ok())
            .context("this machine's name isn't one a node can have: pass --node <name> (letters, digits, - and _)")?,
    };
    // asked now, so nothing is asked once the board has let this machine in
    let root = setup::publish_root(root, &p.home, &mut m)?.display().to_string();
    let key = pointman_vault::MachineKey::load(&crate::secrets::default_key_file()).map_err(|e| anyhow!("{e}"))?;
    let body = claim_body(&l, &name, key.public_key(), force);
    let (token, secrets_stop) = claimed(&l, &body, &mut |line| println!("{line}"), Duration::from_secs(2))?;
    println!("{name} is in: it runs agents for that board, and opens the secrets shared with this machine");
    if secrets_stop {
        println!("{}", secrets_stop_line(&name));
    }
    let init = setup::Init {
        node: Some(&name),
        server: Some(&l.url),
        token: Some(&token),
        root: Some(&root),
        force: true, // may_join has decided
        no_service: false,
        trust_device: &[],
        pin: Some(&l.pin),
    };
    setup::init_here(&init, pin_device)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pinned::tests::{board_with, KEY_A, KEY_B, OTHER, PIN, PINNED};
    use std::sync::{Arc, Mutex};
    use serde_json::json;

    fn link(url: &str, kind: &str) -> String {
        super::super::pair::link(url.trim_start_matches("https://"), Some("studio"), "c0de_-x", PIN, kind)
    }

    #[test]
    fn the_link_pair_prints_is_read_back_and_only_a_machines_on_your_network() {
        let l = parse(&link("https://192.168.1.20:8443", "node")).unwrap();
        assert_eq!(
            l,
            Link {
                url: "https://192.168.1.20:8443".into(),
                host: Some("studio.local".into()),
                code: "c0de_-x".into(),
                pin: PIN.into()
            }
        );
        let e = parse(&link("https://192.168.1.20:8443", "device")).unwrap_err().to_string();
        assert!(e.contains("pairs a phone"), "{e}");
        let e = parse(&link("https://203.0.113.7:8443", "node")).unwrap_err().to_string();
        assert!(e.contains("isn't https on your network"), "{e}");
        assert!(parse("https://example.com").is_err());
        assert!(parse("pointman://pair?kind=node&url=https%3A%2F%2F10.0.0.2")
            .unwrap_err()
            .to_string()
            .contains("missing"));
    }

    fn scratch(tag: &str, toml: Option<&str>) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pointman-join-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent.toml");
        if let Some(t) = toml {
            std::fs::write(&path, t).unwrap();
        }
        path
    }

    #[test]
    fn joining_asks_before_a_new_key_at_the_same_address_and_keeps_another_board() {
        let l = parse(&link("https://192.168.1.20:8443", "node")).unwrap();
        let never = &mut |_: &str| -> Option<String> { panic!("nothing to ask") };
        may_join(&scratch("none", None), &l, false, never).unwrap(); // a new machine
        let same = format!("server = \"https://192.168.1.20:8443\"\ntoken = \"t\"\npin = \"{PIN}\"\n");
        may_join(&scratch("same", Some(&same)), &l, false, never).unwrap(); // the same board and key: again
                                                                            // the same address with another key: asked, and no keeps the file as it was
        let other_key = "server = \"https://192.168.1.20:8443\"\ntoken = \"t\"\npin = \"sha256/b3RoZXI=\"\n";
        let path = scratch("rekeyed", Some(other_key));
        let mut asked = vec![];
        let e = may_join(&path, &l, false, &mut |q| {
            asked.push(q.to_string());
            Some("n".into())
        })
        .unwrap_err();
        assert!(e.to_string().contains("keeps the key it had"), "{e}");
        assert!(asked[0].contains("sha256/b3RoZXI=") && asked[0].contains(PIN), "{asked:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), other_key);
        may_join(&path, &l, false, &mut |_| Some("y".into())).unwrap();
        // a node on another board stays there without --force
        let hosted = "server = \"https://acme.pointman.ai\"\ntoken = \"t\"\n";
        let e = may_join(&scratch("hosted", Some(hosted)), &l, false, never).unwrap_err().to_string();
        assert!(e.contains("is on https://acme.pointman.ai") && e.contains("--force"), "{e}");
        may_join(&scratch("hosted-force", Some(hosted)), &l, true, never).unwrap();
    }

    /// A stand-in board: the claim answers `match` 4821, and each poll the next of `states`.
    fn board(cert: &str, key: &str, states: &[&'static str]) -> (String, Arc<Mutex<Vec<String>>>) {
        board_claiming(cert, key, states, r#"{"claim":"pair_1","secret":"mb_s3cret","match":"4821"}"#)
    }

    fn board_claiming(
        cert: &str,
        key: &str,
        states: &[&'static str],
        claim: &'static str,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let states = Arc::new(Mutex::new(states.to_vec()));
        let heard = Arc::new(Mutex::new(vec![]));
        let kept = heard.clone();
        let url = board_with(
            cert,
            key,
            Arc::new(move |first: &str| {
                kept.lock().unwrap().push(first.to_string());
                if first.starts_with("POST /v1/pair/claim ") {
                    return (201, claim.to_string());
                }
                let state = states.lock().unwrap().remove(0);
                (200, format!(r#"{{"state":"{state}","handle":"nixos","why":"that isn't the number nixos shows"}}"#))
            }),
        );
        (url, heard)
    }

    fn body() -> ClaimBody {
        ClaimBody { code: "c".into(), name: "nixos".into(), vault_key: Some("dmF1bHQ=".into()), ..Default::default() }
    }

    #[test]
    fn the_token_comes_only_with_the_allow() {
        let (url, heard) = board(PINNED, KEY_A, &["pending", "pending", "allowed"]);
        let l = Link { url, host: Some("studio.local".into()), code: "c".into(), pin: PIN.into() };
        let mut said = vec![];
        let token = claimed(&l, &body(), &mut |s| said.push(s.to_string()), Duration::ZERO).unwrap();
        assert_eq!(token, ("mb_s3cret".into(), false));
        assert!(said[0].starts_with("On studio.local, type 4821 to let nixos in."), "{said:?}");
        assert_eq!(heard.lock().unwrap().len(), 4); // the claim, then three polls

        let (url, _) = board(PINNED, KEY_A, &["pending", "denied"]);
        let l = Link { url, host: None, code: "c".into(), pin: PIN.into() };
        let e = claimed(&l, &body(), &mut |_| {}, Duration::ZERO).unwrap_err().to_string();
        assert!(e.contains("not joined: that isn't the number nixos shows"), "{e}");
        let (url, _) = board(PINNED, KEY_A, &["expired"]);
        let l = Link { url, host: None, code: "c".into(), pin: PIN.into() };
        assert!(claimed(&l, &body(), &mut |_| {}, Duration::ZERO).unwrap_err().to_string().contains("ran out"));
    }

    #[test]
    fn joining_again_says_it_replaces_the_node_there_and_that_secrets_stop_opening() {
        // --force asks to replace, with or without an agent.toml here (a machine set up again has none); without it,
        // nothing is sent
        let l = parse(&link("https://192.168.1.20:8443", "node")).unwrap();
        let sent = serde_json::to_value(claim_body(&l, "nixos", "dmF1bHQ=".into(), false)).unwrap();
        assert!(sent.get("replace").is_none(), "{sent}");
        let sent = serde_json::to_value(claim_body(&l, "nixos", "dmF1bHQ=".into(), true)).unwrap();
        assert_eq!((&sent["replace"], &sent["name"], &sent["code"]), (&json!(true), &json!("nixos"), &json!("c0de_-x")));
        let claim = r#"{"claim":"pair_1","secret":"mb_s3cret","match":"4821","replaces":true,"secrets_stop":true}"#;
        let (url, _) = board_claiming(PINNED, KEY_A, &["allowed"], claim);
        let l = Link { url, host: Some("studio.local".into()), code: "c".into(), pin: PIN.into() };
        let mut said = vec![];
        let got = claimed(&l, &ClaimBody { replace: true, ..body() }, &mut |s| said.push(s.to_string()), Duration::ZERO);
        assert_eq!(got.unwrap(), ("mb_s3cret".into(), true));
        assert!(said[0].starts_with("On studio.local, type 4821 to let nixos in, in place of its node there now."));
        assert!(secrets_stop_line("nixos").contains("until they're shared again: `pointman secrets add <NAME>`"));
    }

    #[test]
    fn a_board_with_another_key_gets_no_claim() {
        let (url, heard) = board(OTHER, KEY_B, &[]);
        let l = Link { url, host: None, code: "c".into(), pin: PIN.into() };
        let e = claimed(&l, &body(), &mut |_| {}, Duration::ZERO).unwrap_err().to_string();
        assert!(e.contains("another key"), "{e}");
        assert!(heard.lock().unwrap().is_empty(), "nothing was sent");
    }
}
