//! `sudo pointman pair [--machine]` and `pointman pair --close` (MB-1012): on a board `pointman up` made, a phone, a
//! Mac's app or another machine pairs with it at home, with no cloud.
//!
//! 1. The board's door to the Wi-Fi opens (asked once; core.toml's `lan`): Python's core serves it over TLS with its
//!    own certificate, whose key the QR pins.
//! 2. This machine's own key (root's: hence sudo) signs a code; the QR, or for a machine the link, carries it with
//!    core's address and the pin.
//! 3. When the new device claims it, its name and address show here, and the person types the 4-digit number it
//!    shows: a wrong one, or none, says no and burns the code. A phone let in can approve for its person.
//!
//! What it doesn't stop is what `pointman approve` doesn't (approve.rs): sudo with no password, or an agent that
//! changes this binary, its folder or your PATH.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::setup::{self, Places};
use super::{approve, machine, up};
use crate::config;

/// The door's first port tried, on this machine's Wi-Fi address.
const DOOR_PORT: u16 = 8443;

pub fn run(as_machine: bool, close: bool) -> Result<()> {
    if close {
        return close_door(&Places::here());
    }
    machine::as_root("pointman pair")?;
    let p = Places::here(); // HOME is its person's again, under sudo
    let mut c = this_board(&p)?;
    let key_path = machine::sign_key_path();
    approve::ready(&config::default_config_path(), &key_path, approve::on_board, machine::key)?;
    let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").context("no terminal to ask on")?;
    let now = wifi_address();
    let ask = match &c.lan {
        None => {
            let ip = door_address(now.context("this machine has no network address to open the board's door on")?)?;
            Some((ip, format!("Open this board to your Wi-Fi, so a phone or machine at home can reach it ({ip})?")))
        }
        // its address changed while the door was open (MB-1130): core says it's shut, or still holds the old socket and
        // says open; the door moves only on a yes, as the network may be another one (a café's)
        Some(lan) => match (now, moved(lan, door_said(&c.data).as_deref(), gone)) {
            (Some(ip), true) => Some((
                door_address(ip)?,
                format!("The board's door to the Wi-Fi is on {lan}, and this machine isn't any more: open it on {ip} instead?"),
            )),
            _ => None,
        },
    };
    let was = c.lan.clone();
    let opens = ask.is_some();
    if let Some((ip, question)) = ask {
        write!(tty, "{question} [y/N] ")?;
        if !matches!(line(&tty)?.as_str(), "y" | "Y" | "yes") {
            let stays = if c.lan.is_some() { "shut" } else { "closed" };
            bail!("the door stays {stays}: nothing can pair from the Wi-Fi");
        }
        c.lan = Some(format!("{ip}:{}", first_free_on(ip, DOOR_PORT)?));
    }
    let lan = c.lan.clone().unwrap_or_default();
    let (sk, _) = machine::sign_key(&key_path, false)?;
    let here = config::load(&config::Overrides::default())?.machine;
    let core = super::board()?.core(None)?;
    let ws = core.get("/v1/node/devices")?["ws"].as_str().unwrap_or_default().to_string();
    let kind = if as_machine { "node" } else { "device" };
    let sign = |op: &str, more: &[(&'static str, Value)]| {
        let (ts, nonce) = approve::fresh();
        let mut payload: BTreeMap<&str, Value> = BTreeMap::from([
            ("machine", json!(here)),
            ("nonce", json!(nonce)),
            ("op", json!(op)),
            ("ts", json!(ts)),
            ("ws", json!(ws)),
        ]);
        payload.extend(more.iter().cloned());
        approve::signed_body(&sk, &payload)
    };
    let open = || {
        let pin = door_pin(&c.data, &lan, Duration::from_secs(90))?;
        Ok((pin, open_pairing(&core, &sign("pairing.open", &[("kind", json!(kind))])?)?))
    };
    let (pin, opened) = if opens { through_door(&p, &c, was, &mut setup::Real, open)? } else { open()? };
    let id = opened["id"].as_str().context("core didn't say the pairing's id")?.to_string();
    let link = link(&lan, config::short_hostname().as_deref(), opened["code"].as_str().unwrap_or_default(), &pin, kind);
    if as_machine {
        writeln!(tty, "On the other machine, on this Wi-Fi:\n\n  pointman join '{link}'\n")?;
    } else {
        writeln!(tty, "{}\nScan it with the Pointman app on your phone (on this Wi-Fi), or open the link:\n{link}\n", qr_text(&link)?)?;
    }
    writeln!(tty, "It works once, for 10 minutes. Waiting…")?;
    let claim = wait_for_claim(&core, &id)?;
    write!(tty, "{}", asked(&claim))?;
    let typed = line(&tty)?;
    if typed.is_empty() {
        core.post(&format!("/v1/node/pairings/{id}/deny"), &sign("pairing.deny", &[("id", json!(id))])?)?;
        bail!("said no: {} isn't paired, and the code is burnt", name_of(&claim));
    }
    let body = sign("pairing.allow", &[("id", json!(id)), ("match", json!(typed))])?;
    let (status, answer) = core.request("POST", &format!("/v1/node/pairings/{id}/allow"), Some(&body), &[])?;
    match status {
        s if s < 400 => {}
        403 => bail!("that isn't the number {} shows: it's denied and the code is burnt. Run it again", name_of(&claim)),
        _ => bail!("core didn't take it: {}", answer["message"].as_str().unwrap_or("refused")),
    }
    Ok(writeln!(
        tty,
        "{} is in{}",
        name_of(&claim),
        if as_machine { ": its node starts there now" } else { ", and can approve for you" }
    )?)
}

/// A code for the new device or machine, from core.
fn open_pairing(core: &super::api::Core, signed: &Value) -> Result<Value> {
    let (status, opened) = core.request("POST", "/v1/node/pairings", Some(signed), &[])?;
    if status == 404 {
        bail!("this core doesn't pair from the machine: it takes that only on a board `pointman up` made");
    }
    if status >= 400 {
        bail!("core didn't open a pairing: {}", approve::refusal(&opened));
    }
    Ok(opened)
}

/// Opens the board's door on `c.lan`, then a pairing (`open`). Without one the door goes back to how it `was`: a
/// refused `pair` never leaves the board open to the Wi-Fi (MB-1214).
fn through_door<T>(
    p: &Places,
    c: &up::CoreToml,
    was: Option<String>,
    m: &mut dyn setup::Machine,
    open: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let set = |c: &up::CoreToml, m: &mut dyn setup::Machine| {
        up::write_private(&up::core_toml_path(p), &up::core_toml_text(c)?)?;
        up::restart_core(p, m)
    };
    set(c, m).and_then(|()| open()).map_err(|e| match set(&up::CoreToml { lan: was, ..c.clone() }, m) {
        Ok(()) => anyhow::anyhow!("{e:#}. The door to the Wi-Fi it opened is shut again"),
        Err(shut) => anyhow::anyhow!(
            "{e:#}. The door to the Wi-Fi may still be open ({shut:#}): `pointman pair --close` shuts it"
        ),
    })
}

/// The board `pointman up` made here, when this machine's node is on it; anywhere else nothing changes, and it says
/// to pair from the apps.
fn this_board(p: &Places) -> Result<up::CoreToml> {
    let apps = "pair a phone from your apps (/pair) instead";
    let c = up::read_core_toml(p)?.with_context(|| {
        format!("`pointman pair` pairs with a board `pointman up` made on this machine, and there's none here: {apps}")
    })?;
    let text = std::fs::read_to_string(&p.agent_toml).unwrap_or_default();
    let server = super::board_from(&text).map(|b| b.server).unwrap_or_default();
    if !up::is_this_board(&server, &c) {
        bail!("this machine's node is on {server}, not the board `pointman up` made here: {apps}");
    }
    Ok(c)
}

/// `pointman pair --close`: the door shut, so nothing on the Wi-Fi reaches the board. What's paired stays paired.
fn close_door(p: &Places) -> Result<()> {
    let mut c = this_board(p)?;
    if c.lan.take().is_none() {
        println!("The board's door to the Wi-Fi is closed already");
        return Ok(());
    }
    up::write_private(&up::core_toml_path(p), &up::core_toml_text(&c)?)?;
    up::restart_core(p, &mut setup::Real)?;
    let again = super::sudo_pointman("pair");
    println!("Closed the board's door to the Wi-Fi: devices paired with it reach it again once `{again}` opens it");
    Ok(())
}

/// The line `pointman status` adds on a board `up` made: whether its door is open, and where.
pub fn status_line(p: &Places) -> Option<String> {
    let c = up::read_core_toml(p).ok()??;
    Some(door_line(c.lan.as_deref(), door_said(&c.data).as_deref(), wifi_address(), gone))
}

/// What core last said of its door (server/door.py): `open <url> pin <pin>` or `shut <why>`; none while it's stopped.
fn door_said(data: &Path) -> Option<String> {
    std::fs::read_to_string(data.join("tls/door")).ok().map(|s| s.trim().to_string())
}

/// Whether the door at `lan` is shut because this machine isn't on its address any more (`gone`). Core says so
/// (`shut …`), or, when the address went while core kept running, still says `open`: the socket it bound stays.
fn moved(lan: &str, said: Option<&str>, gone: impl Fn(std::net::IpAddr) -> bool) -> bool {
    let on = lan.rsplit_once(':').and_then(|(host, _)| host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok());
    said.is_some() && on.is_some_and(gone)
}

/// Whether `ip` is no longer one of this machine's addresses: binding it fails as core's door does (door.py's
/// EADDRNOTAVAIL). Anything else (a link-local address without its scope) counts as still here.
fn gone(ip: std::net::IpAddr) -> bool {
    std::net::TcpListener::bind((ip, 0)).is_err_and(|e| e.kind() == std::io::ErrorKind::AddrNotAvailable)
}

fn door_line(
    lan: Option<&str>,
    said: Option<&str>,
    now: Option<std::net::IpAddr>,
    gone: impl Fn(std::net::IpAddr) -> bool,
) -> String {
    let Some(lan) = lan else {
        return format!("Wi-Fi door: closed (`{}` opens it to pair a phone)", super::sudo_pointman("pair"));
    };
    let host = lan.rsplit_once(':').map_or(lan, |(host, _)| host.trim_matches(['[', ']']));
    if moved(lan, said, gone) {
        let why = said.and_then(|s| s.strip_prefix("shut ")).map_or_else(
            || format!("this machine isn't on {host} any more (its network or address changed)"),
            str::to_string,
        );
        let fix = match now {
            Some(ip) => format!("`{}` opens it on {ip} (asked first)", super::sudo_pointman("pair")),
            None => format!("`{}` opens it again once this machine is on a network", super::sudo_pointman("pair")),
        };
        return format!("Wi-Fi door: shut, {why}. {fix}, `pointman pair --close` shuts it");
    }
    match said.and_then(|s| s.strip_prefix("shut ")) {
        Some(why) => format!("Wi-Fi door: shut, {why}. The board tries again every 10 s; `pointman pair --close` shuts it"),
        None => format!("Wi-Fi door: open on https://{lan} (`pointman pair --close` shuts it)"),
    }
}

fn line(tty: &std::fs::File) -> Result<String> {
    let mut said = String::new();
    BufReader::new(tty).read_line(&mut said)?;
    Ok(said.trim().to_string())
}

/// This machine's address on its network: the one a packet to the LAN would leave from (none is sent).
fn wifi_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("10.255.255.255:1").ok()?;
    Some(s.local_addr().ok()?.ip()).filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
}

/// `ip` when it's on your own network only (private, link-local or unique-local, as `pair::nearby` takes): a door on
/// a public address would put the board on the internet.
fn door_address(ip: std::net::IpAddr) -> Result<std::net::IpAddr> {
    if ip.is_loopback() || !pointman_client::pair::nearby(&format!("https://{}", std::net::SocketAddr::new(ip, 1))) {
        bail!("{ip} isn't a private address on your network, and a door there would put the board on the internet: it stays closed");
    }
    Ok(ip)
}

fn first_free_on(ip: std::net::IpAddr, from: u16) -> Result<u16> {
    (from..from.saturating_add(100))
        .find(|&port| std::net::TcpListener::bind((ip, port)).is_ok())
        .with_context(|| format!("no free port on {ip} from {from}"))
}

/// The door's pin, once core has made its certificate and listens there (it restarts when the door opens).
fn door_pin(data: &Path, lan: &str, wait: Duration) -> Result<String> {
    let begun = Instant::now();
    loop {
        let pin = std::fs::read_to_string(data.join("tls/pin")).ok().map(|p| p.trim().to_string());
        let open = lan.parse::<std::net::SocketAddr>().is_ok_and(|a| {
            std::net::TcpStream::connect_timeout(&a, Duration::from_secs(1)).is_ok()
        });
        if let (Some(pin), true) = (pin.filter(|p| p.starts_with("sha256/")), open) {
            return Ok(pin);
        }
        if begun.elapsed() > wait {
            bail!("the board's door on {lan} didn't open: `pointman status`, and core's log, say why");
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// What the QR carries (MB-1012): core's address on the Wi-Fi, this machine's `.local` name, the code, the pin.
pub fn link(lan: &str, host: Option<&str>, code: &str, pin: &str, kind: &str) -> String {
    // percent-escaped but for what a URL never needs escaped (RFC 3986's unreserved)
    let q = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    let host = host.map(|h| format!("&host={}", q(&format!("{h}.local")))).unwrap_or_default();
    format!("pointman://pair?url={}{host}&code={}&pin={}&kind={kind}", q(&format!("https://{lan}")), q(code), q(pin))
}

/// The link as a QR code for a terminal: two modules a character (▀ ▄ █), with a quiet zone, dark on light.
pub fn qr_text(link: &str) -> Result<String> {
    let code = qrcodegen::QrCode::encode_text(link, qrcodegen::QrCodeEcc::Medium)
        .map_err(|_| anyhow::anyhow!("the link is too long for a QR code"))?;
    let (n, quiet) = (code.size(), 2);
    let dark = |x: i32, y: i32| code.get_module(x, y); // outside the code: light
    let mut out = String::new();
    for y in (-quiet..n + quiet).step_by(2) {
        for x in -quiet..n + quiet {
            // light shows as a block, so the code reads dark on light in a dark terminal too
            out.push(match (dark(x, y), dark(x, y + 1)) {
                (false, false) => '█',
                (false, true) => '▀',
                (true, false) => '▄',
                (true, true) => ' ',
            });
        }
        out.push('\n');
    }
    Ok(out)
}

/// The pairing once it's claimed: while it waits for a claim, every second for 10 minutes at most.
fn wait_for_claim(core: &super::api::Core, id: &str) -> Result<Value> {
    loop {
        let p = core.get(&format!("/v1/node/pairings/{id}"))?;
        match p["state"].as_str() {
            Some("open") => std::thread::sleep(Duration::from_secs(1)),
            Some("pending") => return Ok(p),
            Some("denied") => bail!("not paired: {}", p["why"].as_str().unwrap_or("denied")),
            s => bail!("not paired: the code is {}", s.unwrap_or("gone")),
        }
    }
}

fn name_of(claim: &Value) -> String {
    Some(shown(claim, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| "the new device".into())
}

/// A claim's field as root's terminal shows it: control characters (escape codes, line breaks) dropped, so a claim
/// can't redraw the prompt.
fn shown(claim: &Value, key: &str) -> String {
    claim[key].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).collect()
}

/// What the person reads before typing the number: who asks, from where, and what it'll be able to do.
pub fn asked(claim: &Value) -> String {
    let from = Some(shown(claim, "address")).filter(|a| !a.is_empty()).unwrap_or_else(|| "?".into());
    let mut lines = if claim["kind"] == "node" {
        let mut l = vec![format!("The machine {} asks to join this board, from {from}.", name_of(claim))];
        for (what, key) in [("its key", "machine_key"), ("its vault key", "vault_key")] {
            if claim[key].is_string() {
                l.push(format!("  {what}: {}", shown(claim, key)));
            }
        }
        l.push("  It will run agents here, as you, and open secrets you share with it.".into());
        if claim["replaces"] == true {
            // joining again (MB-1131): the same number as a first join, and the person is told what it replaces
            let name = name_of(claim);
            l.push(format!(
                "  {name} is a machine of yours already: allowing replaces its node, and its old token stops working."
            ));
            if claim["secrets_stop"] == true {
                l.push(format!(
                    "  Secrets shared with {name} stop opening there (a new vault key) until they're shared again."
                ));
            }
        }
        l
    } else {
        vec![
            format!("{} asks to pair as you, from {from} (key {}).", name_of(claim), shown(claim, "device")),
            "  This phone will be able to approve for you.".into(),
        ]
    };
    lines.push("Type the number it shows to let it in, or just press Enter to say no: ".into());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str, server: &str, core_toml: bool) -> Places {
        let home = std::env::temp_dir().join(format!("pointman-pair-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let dir = home.join(".config/pointman");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent.toml"), format!("server = \"{server}\"\ntoken = \"mb_x\"\n")).unwrap();
        if core_toml {
            std::fs::write(
                dir.join("core.toml"),
                "server = \"http://127.0.0.1:18787\"\npython_port = 18787\nrust_port = 18788\ndata = \"/b\"\n\
                 bundle = \"/c\"\npython = \"/p\"\nowner = \"ada\"\nmachine = \"box1\"\n",
            )
            .unwrap();
        }
        Places {
            home: home.clone(),
            config_dir: dir.clone(),
            agent_toml: dir.join("agent.toml"),
            wake_toml: dir.join("wake.toml"),
            allow_file: dir.join("node-allow.toml"),
            mac: true,
            uid: 501,
            uv: Err("no uv in tests".into()),
        }
    }

    #[test]
    fn on_a_hosted_board_pair_changes_nothing_and_says_to_pair_from_the_apps() {
        for (tag, server, core_toml) in
            [("hosted", "https://acme.pointman.ai", true), ("hosted-only", "https://acme.pointman.ai", false)]
        {
            let p = scratch(tag, server, core_toml);
            let before = std::fs::read_to_string(p.config_dir.join("core.toml")).ok();
            let err = this_board(&p).unwrap_err().to_string();
            assert!(err.contains("pair a phone from your apps (/pair)"), "{tag}: {err}");
            assert!(close_door(&p).is_err(), "{tag}");
            assert_eq!(std::fs::read_to_string(p.config_dir.join("core.toml")).ok(), before, "{tag}: unchanged");
        }
        let here = scratch("local", "http://127.0.0.1:18787", true);
        assert_eq!(this_board(&here).unwrap().machine, "box1");
    }

    /// Notes what's run, and core.toml's `lan` as each command ran.
    struct Fake(std::path::PathBuf, Vec<(String, Option<String>)>);

    impl setup::Machine for Fake {
        fn run(&mut self, argv: &[String]) -> std::io::Result<setup::Ran> {
            let c: up::CoreToml = toml::from_str(&std::fs::read_to_string(&self.0)?).unwrap();
            self.1.push((argv.join(" "), c.lan));
            Ok(setup::Ran { ok: true, stdout: String::new(), stderr: String::new() })
        }
        fn tty(&self) -> bool {
            false
        }
        fn ask(&mut self, _: &str) -> Option<String> {
            None
        }
        fn sleep(&mut self, _: Duration) {}
    }

    #[test]
    fn a_refused_pair_shuts_the_door_it_opened() {
        let refused = json!({"error": {"code": "forbidden", "message": "signed.device: not this machine's own key that's in"}});
        let (server, heard) = approve::tests::stand_in(vec![(403, refused), (201, json!({"id": "pair_1"}))]);
        let core = super::super::api::Core::new(&server, "t").unwrap();
        let p = scratch("refused", "http://127.0.0.1:18787", true);
        let path = up::core_toml_path(&p);
        let lan = || this_board(&p).unwrap().lan;
        let mut c = this_board(&p).unwrap();
        c.lan = Some("192.168.1.20:8443".into());
        let mut m = Fake(path.clone(), vec![]);
        // core says no: the door it opened is shut again, and core restarted without it
        let e = through_door(&p, &c, None, &mut m, || open_pairing(&core, &json!({}))).unwrap_err().to_string();
        let hint = super::super::sudo_pointman("machine key");
        assert!(e.contains("not this machine's own key") && e.contains(&hint), "{e}");
        assert!(e.ends_with("is shut again"), "{e}");
        assert_eq!(lan(), None);
        let doors: Vec<_> = m.1.iter().map(|(_, lan)| lan.as_deref()).collect();
        assert_eq!(doors, [Some("192.168.1.20:8443"), None]);
        // a pairing opened: the door stays open for it
        let mut m = Fake(path, vec![]);
        through_door(&p, &c, None, &mut m, || open_pairing(&core, &json!({}))).unwrap();
        assert_eq!(lan(), c.lan);
        assert_eq!(m.1.len(), 1);
        // moved from an address it had left: it's back on that one, not open on the new one
        through_door(&p, &c, Some("10.0.0.2:8443".into()), &mut m, || -> Result<()> { bail!("no") }).unwrap_err();
        assert_eq!(lan().as_deref(), Some("10.0.0.2:8443"));
        assert_eq!(heard.join().unwrap().len(), 2);
    }

    #[test]
    fn the_link_carries_cores_address_its_name_the_code_and_the_pin() {
        let got = link("192.168.1.20:8443", Some("studio"), "abc_-12", "sha256/E1r+j/w=", "device");
        assert_eq!(
            got,
            "pointman://pair?url=https%3A%2F%2F192.168.1.20%3A8443&host=studio.local&code=abc_-12\
             &pin=sha256%2FE1r%2Bj%2Fw%3D&kind=device"
        );
        assert!(!link("10.0.0.2:8443", None, "c", "sha256/x", "node").contains("host="));
    }

    #[test]
    fn the_qr_code_is_square_with_its_quiet_zone() {
        let text = qr_text(&link("192.168.1.20:8443", Some("studio"), &"x".repeat(24), &"p".repeat(51), "device")).unwrap();
        let rows: Vec<&str> = text.lines().collect();
        let width = rows[0].chars().count();
        assert!(rows.iter().all(|r| r.chars().count() == width));
        assert_eq!(rows.len(), width.div_ceil(2)); // two modules a row
        assert!(rows[0].chars().all(|c| c == '█')); // the quiet zone: light
    }

    #[test]
    fn the_person_reads_who_asks_and_what_a_phone_will_be_able_to_do() {
        let phone = json!({"kind": "device", "name": "James's iPhone", "address": "192.168.1.30", "device": "1A2B"});
        let said = asked(&phone);
        assert!(said.contains("James's iPhone asks to pair as you, from 192.168.1.30 (key 1A2B)"), "{said}");
        assert!(said.contains("This phone will be able to approve for you."), "{said}");
        assert!(said.ends_with("or just press Enter to say no: "), "{said}");
        let box2 = json!({"kind": "node", "name": "nixos", "address": "192.168.1.31", "machine_key": "AA", "vault_key": "BB"});
        let said = asked(&box2);
        assert!(said.contains("The machine nixos asks to join") && said.contains("its vault key: BB"), "{said}");
        assert!(!said.contains("replaces"), "{said}");
        // joining again: who asks and from where as a first join, then what it replaces and what stops opening
        let again = json!({"kind": "node", "name": "nixos", "address": "192.168.1.31", "vault_key": "CC",
                           "replaces": true, "secrets_stop": true});
        let said = asked(&again);
        assert!(said.starts_with("The machine nixos asks to join this board, from 192.168.1.31."), "{said}");
        assert!(said.contains("nixos is a machine of yours already: allowing replaces its node"), "{said}");
        assert!(said.contains("Secrets shared with nixos stop opening there"), "{said}");
        let kept = json!({"kind": "node", "name": "nixos", "address": "192.168.1.31", "replaces": true});
        assert!(!asked(&kept).contains("Secrets shared"));
    }

    #[test]
    fn a_claims_control_characters_never_reach_the_terminal() {
        for evil in ["\x1b[2JYour Mac", "iPhone\rAllow", "iPhone\nType 1234"] {
            let said = asked(&json!({"kind": "device", "name": evil, "address": format!("10.0.0.9{evil}"), "device": evil}));
            assert!(!said.chars().any(|c| c.is_control() && c != '\n'), "{said:?}");
            assert_eq!(said.lines().count(), 3, "{said:?}"); // its own three lines, none added
            let said = asked(&json!({"kind": "node", "name": evil, "address": "10.0.0.9", "machine_key": evil}));
            assert!(!said.contains('\x1b') && !said.contains('\r') && said.lines().count() == 4, "{said:?}");
            assert!(!name_of(&json!({"name": evil})).chars().any(char::is_control));
        }
    }

    #[test]
    fn the_door_opens_only_on_a_private_address() {
        for ok in ["192.168.1.20", "10.0.0.2", "172.16.4.1", "169.254.3.4", "fd12::1", "fe80::1"] {
            assert!(door_address(ok.parse().unwrap()).is_ok(), "{ok}");
        }
        for public in ["203.0.113.7", "8.8.8.8", "2001:db8::1", "2606:4700::1111", "127.0.0.1"] {
            let e = door_address(public.parse().unwrap()).unwrap_err().to_string();
            assert!(e.contains("isn't a private address"), "{public}: {e}");
        }
    }

    #[test]
    fn a_door_shut_by_a_new_address_says_why_and_how_to_open_it_there() {
        let (lan, now) = (Some("192.168.1.20:8443"), Some("192.168.1.31".parse().unwrap()));
        let old: std::net::IpAddr = "192.168.1.20".parse().unwrap();
        let (left, stayed) = (|ip| ip == old, |_| false);
        let gone = "shut this machine isn't on 192.168.1.20 any more (its network or address changed), so nothing listens on 192.168.1.20:8443";
        let line = door_line(lan, Some(gone), now, left);
        assert!(line.starts_with("Wi-Fi door: shut, this machine isn't on 192.168.1.20 any more"), "{line}");
        let opens = format!("`{}` opens it on 192.168.1.31 (asked first)", super::super::sudo_pointman("pair"));
        assert!(line.contains(&opens), "{line}");
        assert!(moved(lan.unwrap(), Some(gone), left));
        // the address went while core kept running: its old socket stays bound and it still says open, so the
        // machine's own addresses decide, and pair offers to move it as above
        let open = Some("open https://192.168.1.20:8443 pin sha256/x");
        let line = door_line(lan, open, now, left);
        assert!(line.starts_with("Wi-Fi door: shut, this machine isn't on 192.168.1.20 any more"), "{line}");
        assert!(line.contains(&opens), "{line}");
        assert!(moved(lan.unwrap(), open, left));
        assert!(door_line(lan, open, None, left).contains("opens it again once this machine is on a network"));
        // shut on the address it still has (its port taken): it opens again by itself, and pair doesn't move it
        let taken = "shut another program listens on 192.168.1.20:8443";
        assert!(door_line(lan, Some(taken), Some(old), stayed).contains("tries again every 10 s"));
        assert!(!moved(lan.unwrap(), Some(taken), stayed));
        // open where it is, or core stopped (it says nothing), or no door
        assert_eq!(door_line(lan, open, now, stayed), "Wi-Fi door: open on https://192.168.1.20:8443 (`pointman pair --close` shuts it)");
        assert!(!moved(lan.unwrap(), open, stayed));
        assert_eq!(door_line(lan, None, now, left), "Wi-Fi door: open on https://192.168.1.20:8443 (`pointman pair --close` shuts it)");
        assert!(!moved(lan.unwrap(), None, left));
        assert!(door_line(None, None, now, left).starts_with("Wi-Fi door: closed"));
    }

    #[test]
    fn an_address_this_machine_hasnt_got_is_gone() {
        assert!(!gone("127.0.0.1".parse().unwrap()));
        assert!(gone("192.0.2.77".parse().unwrap()), "TEST-NET-1 is no machine's own address");
    }

    #[test]
    fn rewriting_core_toml_keeps_its_owner() {
        // `pair` runs as root: core.toml is rewritten in place (same file, so the same owner), never replaced
        let p = scratch("owner", "http://127.0.0.1:18787", true);
        let path = up::core_toml_path(&p);
        let before = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&path).unwrap());
        let mut c = this_board(&p).unwrap();
        c.lan = Some("192.168.1.20:8443".into());
        up::write_private(&path, &up::core_toml_text(&c).unwrap()).unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(std::os::unix::fs::MetadataExt::ino(&after), before);
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&after.permissions()) & 0o777, 0o600);
    }

    #[test]
    fn what_is_signed_verifies_against_the_machines_key() {
        use p256::ecdsa::signature::Verifier;
        let sk = <p256::ecdsa::SigningKey as p256::elliptic_curve::Generate>::generate();
        let (ts, nonce) = approve::fresh();
        let payload = BTreeMap::from([
            ("id", json!("pair_3")),
            ("match", json!("4821")),
            ("nonce", json!(nonce)),
            ("op", json!("pairing.allow")),
            ("ts", json!(ts)),
        ]);
        let body = approve::signed_body(&sk, &payload).unwrap();
        let text = body["signed"]["payload"].as_str().unwrap();
        assert!(text.starts_with("{\"id\":\"pair_3\",\"match\":\"4821\""), "{text}");
        let sig = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body["signed"]["signature"].as_str().unwrap()).unwrap();
        let sig = p256::ecdsa::Signature::from_slice(&sig).unwrap();
        sk.verifying_key().verify(format!("{}{text}", crate::signed::PREFIX).as_bytes(), &sig).unwrap();
    }
}
