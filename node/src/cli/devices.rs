//! `pointman devices list | add | remove` (James, thread 4551 [5364]): your phones and Macs, and machines,
//! each one in or waiting, and whether this machine trusts them. They're one network (terminals-signing.md, "One check per device"; James, 1018
//! [8579]): a device that's in works on every machine. A device is in once you sign in on it (VEL-100), each
//! machine pins one device itself (`pointman init`, your network's first device) and takes core's word for the
//! rest. A machine that's in lets a removed device back in itself (`sudo pointman devices add`, [8608], [8628]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use clap::{Args, Subcommand};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{json, Value};

use crate::{config, signed, wakes};

#[derive(Args)]
#[command(after_help = "A device's fingerprint is under Settings › This device on it. A device is in once you \
                        sign in on it, and then works on every machine; one you removed comes back from one that's \
                        in (Settings › Devices › Let in, or sudo pointman devices add on a machine that's in). \
                        What needs a signature here: pointman allow --require-signed.")]
pub struct DevicesArgs {
    #[command(subcommand)]
    pub cmd: DevicesCmd,
}

#[derive(Subcommand)]
pub enum DevicesCmd {
    /// Your devices and machines, in or waiting, and whether this machine trusts them
    List {
        /// The allowlist [default: ~/.config/pointman/node-allow.toml]
        #[arg(long, hide = true)]
        allow_file: Option<PathBuf>,
    },
    /// Let a waiting device in, signed with this machine's key (sudo; this machine must be in)
    Add {
        /// Its fingerprint (Settings › This device on it) or its name
        device: String,
    },
    /// Unpin a device pinned here (an old key, or a lost first device)
    Remove {
        fingerprint: String,
        /// The allowlist [default: ~/.config/pointman/node-allow.toml]
        #[arg(long, hide = true)]
        allow_file: Option<PathBuf>,
    },
}

pub fn run(a: DevicesArgs) -> Result<()> {
    let allowed = |f: Option<PathBuf>| f.map(|p| config::expand(&p)).unwrap_or_else(wakes::default_allow_file);
    match a.cmd {
        DevicesCmd::List { allow_file } => {
            let listed = super::board().and_then(|b| b.core(None)).and_then(|c| c.get("/v1/node/devices"));
            for line in list(&allowed(allow_file), listed.as_ref().map_err(|e| format!("{e:#}")))? {
                println!("{line}");
            }
        }
        DevicesCmd::Add { device } => println!("{}", add(&device, &super::machine::sign_key_path())?),
        DevicesCmd::Remove { fingerprint, allow_file } => println!("{}", remove(&allowed(allow_file), &fingerprint)?),
    }
    Ok(())
}

/// In the network: a root or let in (core's `state`), as against waiting to be let in.
pub fn is_in(d: &Value) -> bool {
    matches!(d["state"].as_str(), Some("root" | "joined"))
}

/// What's known of your network's first device, the one a machine pins (James, 1018 [8580]; shipwright, 8284
/// [8587], [8667]): the device that's in without being let in and is pinned on every machine, as the apps read
/// it. Every other device's joins lead back to it.
pub enum First<'a> {
    /// That device.
    Is(&'a Value),
    /// None of the devices that are in without a join is pinned on every machine, or more than one is: which is
    /// the first device isn't settled, and it's asked, never guessed. Those devices, and the ones of them pinned
    /// everywhere.
    Unsettled { unjoined: Vec<&'a Value>, everywhere: Vec<&'a Value> },
    /// None of your devices is in yet: the one a machine pins first becomes the first device.
    NoneIn,
}

/// The machines that pinned a device (core's `roots_on`).
fn roots_on(d: &Value) -> BTreeSet<&str> {
    d["roots_on"].as_array().map(Vec::as_slice).unwrap_or_default().iter().filter_map(Value::as_str).collect()
}

/// In without a join, and pinned on every machine any device is pinned on: nothing lets such a device in.
fn pinned_everywhere(devices: &[Value], d: &Value) -> bool {
    let every: BTreeSet<&str> = devices.iter().flat_map(roots_on).collect();
    is_in(d) && d["approved_by"].is_null() && !every.is_empty() && roots_on(d).is_superset(&every)
}

pub fn first_device(devices: &[Value]) -> First<'_> {
    let unjoined: Vec<&Value> = devices.iter().filter(|d| is_in(d) && d["approved_by"].is_null()).collect();
    if unjoined.is_empty() {
        return First::NoneIn;
    }
    let everywhere: Vec<&Value> = unjoined.iter().copied().filter(|d| pinned_everywhere(devices, d)).collect();
    match everywhere.as_slice() {
        [one] => First::Is(one),
        _ => First::Unsettled { unjoined, everywhere },
    }
}

/// Why the first device isn't settled, as a sentence's start, for `devices` and `init`.
pub fn unsettled(everywhere: &[&Value]) -> String {
    let names: Vec<&str> = everywhere.iter().map(|d| d["name"].as_str().unwrap_or("a device")).collect();
    match names.as_slice() {
        [] => "No device of yours is pinned on every machine yet, so your network's first device isn't settled".into(),
        _ => format!(
            "{} are each pinned on every machine without being let in, so your network's first device isn't settled",
            names.join(" and ")
        ),
    }
}

/// A device's fingerprint, from its key: never core's word for it.
pub fn fingerprint_of(d: &Value) -> Option<String> {
    signed::fingerprint(d["key"].as_str().unwrap_or_default()).ok()
}

/// What `init` pins: the device with this fingerprint among the ones core lists (`GET /v1/node/devices`, with
/// this machine's token), and the workspace they sign for. A waiting device is refused while any is in: it's
/// let in from one that's in. With none in yet, the one pinned becomes the network's first device.
pub fn pick(got: &Value, fingerprint: &str) -> Result<(String, signed::Device)> {
    let want = signed::normalize(fingerprint);
    if want.len() != 19 {
        bail!("a fingerprint is 16 hex characters, like 3F2A-91C0-77DE-1B44");
    }
    let Some(ws) = got["ws"].as_str().filter(|w| !w.is_empty()) else {
        bail!("core didn't say this machine's workspace")
    };
    let devices = got["devices"].as_array().map(Vec::as_slice).unwrap_or_default();
    let Some(d) = devices.iter().find(|d| fingerprint_of(d).as_deref() == Some(want.as_str())) else {
        bail!("no device {want} among the workspace owners' devices: check the fingerprint on the device (Settings › This device)")
    };
    let name = d["name"].as_str().unwrap_or("a device").to_string();
    if !is_in(d) && devices.iter().any(is_in) {
        bail!("{name} ({want}) is waiting: let it in from Settings › Devices first");
    }
    let device = signed::Device {
        name,
        key: d["key"].as_str().unwrap_or_default().to_string(),
        fingerprint: want,
        handle: d["handle"].as_str().unwrap_or_default().to_string(),
        added: SystemTime::now().duration_since(UNIX_EPOCH).map(|t| t.as_secs() as i64).unwrap_or(0),
    };
    Ok((ws.to_string(), device))
}

/// `pointman init`'s pin: a device that's in (`pick`); what to say.
pub fn pin(file: &Path, fingerprint: &str) -> Result<String> {
    let got = super::board()?.core(None)?.get("/v1/node/devices")?;
    let (ws, device) = pick(&got, fingerprint)?;
    wakes::pin_device(file, device.clone(), &ws).map_err(anyhow::Error::msg)?;
    let pinned =
        format!("{} (@{}, {}) is pinned here, for workspace {ws}", device.name, device.handle, device.fingerprint);
    let devices = got["devices"].as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(match first_device(devices) {
        First::Is(first) if fingerprint_of(first).as_deref() != Some(device.fingerprint.as_str()) => format!(
            "{pinned}. Your network's first device is {} ({}): with it pinned, every device of yours that's in \
             works here",
            first["name"].as_str().unwrap_or("a device"),
            fingerprint_of(first).unwrap_or_default()
        ),
        _ => format!("{pinned}: every device of yours that's in works here"),
    })
}

pub fn remove(file: &Path, fingerprint: &str) -> Result<String> {
    let left = wakes::unpin_device(file, fingerprint).map_err(anyhow::Error::msg)?;
    Ok(format!(
        "{} is no longer pinned here ({} left). To take a device out everywhere: Remove, under Settings › Devices \
         on one of your devices",
        signed::normalize(fingerprint),
        left.len()
    ))
}

/// `sudo pointman devices add <device>`: lets a device in with this machine's key (`POST
/// /v1/node/devices/{id}/join`, as the node). sudo's password is the check, as Face ID is on a phone.
pub fn add(which: &str, key_file: &Path) -> Result<String> {
    super::machine::as_root("pointman devices add")?;
    let (sk, _) = super::machine::sign_key(key_file, false)?;
    let core = super::board()?.core(None)?;
    let got = core.get("/v1/node/devices")?;
    let mut nonce = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut nonce);
    let nonce: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|t| t.as_secs() as i64).unwrap_or(0);
    let (path, body, name, fp) = join(&got, which, &sk, ts, &nonce)?;
    let (status, answer) = core.request("POST", &path, Some(&body), &[])?;
    if status >= 400 {
        let why = answer["message"].as_str().unwrap_or("refused");
        if status == 403 && why.contains("isn't in") {
            bail!("this machine isn't in yet: let it in from one of your devices first (Settings › Devices)");
        }
        bail!("core didn't let {name} in: {why}");
    }
    Ok(format!("{name} ({fp}) is in, let in by this machine: it works on every machine now"))
}

/// The join for `which` (a fingerprint or a name, among the devices core lists), signed with the machine's
/// key as the apps sign theirs (§3's envelope: `pointman-sig-v1\n` and the payload, sorted, with no spaces;
/// raw r‖s): where it goes, what's sent, and the device's name and fingerprint.
pub fn join(
    got: &Value,
    which: &str,
    sk: &SigningKey,
    ts: i64,
    nonce: &str,
) -> Result<(String, Value, String, String)> {
    let Some(ws) = got["ws"].as_str().filter(|w| !w.is_empty()) else {
        bail!("core didn't say this machine's workspace")
    };
    let devices = got["devices"].as_array().map(Vec::as_slice).unwrap_or_default();
    let want = signed::normalize(which);
    let by_fp: Vec<&Value> = devices.iter().filter(|d| fingerprint_of(d).as_deref() == Some(want.as_str())).collect();
    let found = if !by_fp.is_empty() {
        by_fp
    } else {
        devices.iter().filter(|d| d["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(which.trim()))).collect()
    };
    let d = match found.as_slice() {
        [d] => *d,
        [] => bail!("no device {which} among your devices: pointman devices list lists them"),
        more => bail!("{} devices are called {which}: name one by its fingerprint (pointman devices)", more.len()),
    };
    let name = d["name"].as_str().unwrap_or("a device").to_string();
    let fp = fingerprint_of(d).unwrap_or_default();
    let mine = signed::fingerprint(&super::machine::public_key(sk)).map_err(anyhow::Error::msg)?;
    if fp == mine {
        bail!("that's this machine: one of your devices lets it in (Settings › Devices)");
    }
    if !d["approved_by"].is_null() {
        bail!("{name} is in already");
    }
    if pinned_everywhere(devices, d) {
        match first_device(devices) {
            First::Is(_) => {
                bail!("{name} is your network's first device: it lets the others in, and nothing lets it in")
            }
            _ => bail!("{name} is pinned on every machine: nothing lets it in"),
        }
    }
    let Some(id) = d["id"].as_str().filter(|i| !i.is_empty()) else { bail!("core didn't say {name}'s id") };
    let payload: BTreeMap<&str, Value> = BTreeMap::from([
        ("device", json!(fp)),
        ("key", d["key"].clone()),
        ("name", json!(name)),
        ("nonce", json!(nonce)),
        ("op", json!("device.join")),
        ("ts", json!(ts)),
        ("ws", json!(ws)),
    ]);
    let text = serde_json::to_string(&payload)?;
    let sig: Signature = sk.sign(format!("{}{text}", signed::PREFIX).as_bytes());
    let body = json!({"signed": {"device": mine, "payload": text, "signature": B64.encode(sig.to_bytes())}});
    Ok((format!("/v1/node/devices/{id}/join"), body, name, fp))
}

/// `devices list`: your devices as core sees them (`GET /v1/node/devices`), each in (and who let it in) or
/// waiting; any pinned here that core no longer lists (a retired key: remove it); whether this machine pins your
/// network's first device; and what needs a signature.
pub fn list(file: &Path, listed: Result<&Value, String>) -> Result<Vec<String>> {
    let allow = wakes::Allow::load(file).map_err(anyhow::Error::msg)?;
    let pinned = |fp: &str| allow.devices.iter().any(|d| signed::normalize(&d.fingerprint) == fp);
    let mut lines = vec!["Your devices:".to_string()];
    let mut known = Vec::new();
    let mut footer = Vec::new();
    match &listed {
        Ok(got) => {
            let all = got["devices"].as_array().map(Vec::as_slice).unwrap_or_default();
            let devices: Vec<(String, &Value)> = all.iter().filter_map(|d| Some((fingerprint_of(d)?, d))).collect();
            let name_of = |fp: &str| {
                let fp = signed::normalize(fp);
                devices.iter().find(|(f, _)| *f == fp).and_then(|(_, d)| d["name"].as_str()).map_or(fp, str::to_string)
            };
            let first = first_device(all);
            let first_fp = match &first {
                First::Is(d) => fingerprint_of(d),
                _ => None,
            };
            for (fp, d) in &devices {
                let (name, handle) = (d["name"].as_str().unwrap_or("a device"), d["handle"].as_str().unwrap_or(""));
                let state = match d["approved_by"].as_str() {
                    _ if !is_in(d) => "Waiting: let it in from Settings › Devices on one that's in".to_string(),
                    Some(by) => format!("In, let in by {}", name_of(by)),
                    None if first_fp.as_deref() == Some(fp.as_str()) => "In, your network's first device".to_string(),
                    None => "In".to_string(),
                };
                lines.push(format!("  {fp}  {name} (@{handle})  {state}"));
                known.push(fp.clone());
            }
            if known.is_empty() {
                lines.push("  (core lists none: a device's app adds it once it's paired)".into());
            }
            match (&first, &first_fp) {
                (First::Is(_), Some(fp)) if !pinned(fp) => footer.push(format!(
                    "This machine doesn't trust your network yet: pointman init pins your network's first device, \
                     {} ({fp})",
                    name_of(fp)
                )),
                (First::Unsettled { everywhere, .. }, _) => {
                    let ask = if allow.devices.is_empty() { ": pointman init asks which it is" } else { "" };
                    footer.push(format!("{}{ask}", unsettled(everywhere)));
                }
                (First::NoneIn, _) if allow.devices.is_empty() && !known.is_empty() => footer.push(
                    "None of your devices is in yet: the one pointman init pins here becomes your network's \
                     first device"
                        .into(),
                ),
                _ => {}
            }
        }
        Err(e) => lines.push(format!("  (core didn't list your devices: {e})")),
    }
    for d in allow.devices.iter().filter(|d| !known.contains(&signed::normalize(&d.fingerprint))) {
        let fp = signed::normalize(&d.fingerprint);
        let why = if listed.is_ok() {
            format!("pinned here, but core no longer has it: pointman devices remove {fp}")
        } else {
            "pinned here".to_string()
        };
        lines.push(format!("  {fp}  {} (@{})  {why}", d.name, d.handle));
    }
    lines.extend(footer);
    let need: Vec<&str> = signed::SIGNABLE.iter().copied().filter(|w| allow.requires(w)).collect();
    lines.push(format!(
        "signed by one of your devices that's in: {}",
        if need.is_empty() { "nothing".to_string() } else { need.join(", ") }
    ));
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use serde_json::json;

    fn key(seed: u8) -> String {
        let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
        base64::engine::general_purpose::STANDARD.encode(sk.verifying_key().to_encoded_point(false).as_bytes())
    }

    fn device(seed: u8, name: &str) -> signed::Device {
        let k = key(seed);
        signed::Device {
            name: name.into(),
            fingerprint: signed::fingerprint(&k).unwrap(),
            key: k,
            handle: "james".into(),
            added: 0,
        }
    }

    #[test]
    fn list_shows_each_device_in_or_waiting_and_the_first_device_pinned_here() {
        let dir = std::env::temp_dir().join(format!("pm-devices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("allow.toml");
        let (mac, phone, ipad) = (device(1, "Mac"), device(2, "iPhone"), device(4, "iPad"));
        let (by_hand, old) = (device(5, "iPhone 2"), device(3, "Mac (old key)"));
        let row = |d: &signed::Device, state: &str, by: Value, on: Value| {
            json!({"fingerprint": d.fingerprint, "key": d.key, "name": d.name, "handle": "james",
                   "state": state, "approved_by": by, "roots_on": on})
        };
        let core = json!({"ws": "ws_1", "devices": [
            // pinned on every machine, with no join: the first device
            row(&mac, "root", Value::Null, json!(["studio", "nixos"])),
            // approved_by as core writes it, lower case: named by the key's fingerprint
            row(&phone, "joined", json!(mac.fingerprint.to_lowercase()), json!([])),
            // pinned by hand on one machine before the network was one, and not let in yet
            row(&by_hand, "root", Value::Null, json!(["studio"])),
            // core's fingerprint is never the one used: the key's is
            {"fingerprint": "0000-0000-0000-0000", "key": ipad.key, "name": "iPad", "handle": "james",
             "state": "waiting", "approved_by": null, "roots_on": []}]});

        // nothing pinned here: the first device to pin
        let lines = list(&file, Ok(&core)).unwrap();
        assert_eq!(
            lines[5],
            format!(
                "This machine doesn't trust your network yet: pointman init pins your network's first device, Mac \
                 ({})",
                mac.fingerprint
            )
        );

        wakes::pin_device(&file, mac.clone(), "ws_1").unwrap();
        wakes::pin_device(&file, old.clone(), "ws_1").unwrap();
        let lines = list(&file, Ok(&core)).unwrap();
        assert_eq!(
            lines,
            [
                "Your devices:".to_string(),
                format!("  {}  Mac (@james)  In, your network's first device", mac.fingerprint),
                format!("  {}  iPhone (@james)  In, let in by Mac", phone.fingerprint),
                format!("  {}  iPhone 2 (@james)  In", by_hand.fingerprint),
                format!(
                    "  {}  iPad (@james)  Waiting: let it in from Settings › Devices on one that's in",
                    ipad.fingerprint
                ),
                format!(
                    "  {0}  Mac (old key) (@james)  pinned here, but core no longer has it: pointman devices remove {0}",
                    old.fingerprint
                ),
                "signed by one of your devices that's in: shell, keys, answer".to_string(),
            ]
        );
        assert!(!lines.iter().any(|l| l.contains("root") || l.contains("studio")), "{lines:?}");

        // core not reached: only what's pinned here, nothing called retired
        let lines = list(&file, Err("offline".into())).unwrap();
        assert_eq!(lines[1], "  (core didn't list your devices: offline)");
        assert_eq!(lines[2], format!("  {}  Mac (@james)  pinned here", mac.fingerprint));
        assert!(!lines.iter().any(|l| l.contains("no longer")), "{lines:?}");

        assert!(remove(&file, &old.fingerprint.to_lowercase()).unwrap().contains("(1 left)"));
        assert!(remove(&file, &old.fingerprint).unwrap_err().to_string().contains("no device"));

        // two pinned on every machine with no join, or none: not settled, and never guessed
        let two = json!({"ws": "ws_1", "devices": [row(&mac, "root", Value::Null, json!(["studio", "nixos"])),
            row(&by_hand, "root", Value::Null, json!(["nixos", "studio"]))]});
        let lines = list(&dir.join("none.toml"), Ok(&two)).unwrap();
        assert_eq!(lines[1], format!("  {}  Mac (@james)  In", mac.fingerprint));
        assert_eq!(
            lines[3],
            "Mac and iPhone 2 are each pinned on every machine without being let in, so your network's first device \
             isn't settled: pointman init asks which it is"
        );
        let apart = json!({"ws": "ws_1", "devices": [row(&mac, "root", Value::Null, json!(["studio"])),
            row(&by_hand, "root", Value::Null, json!(["nixos"]))]});
        let lines = list(&file, Ok(&apart)).unwrap();
        assert_eq!(
            lines[3],
            "No device of yours is pinned on every machine yet, so your network's first device isn't settled"
        );

        // none in yet: pinning one makes it the first device
        let waiting = json!({"ws": "ws_1", "devices": [row(&ipad, "waiting", Value::Null, json!([]))]});
        let empty = dir.join("empty.toml");
        let lines = list(&empty, Ok(&waiting)).unwrap();
        assert_eq!(
            lines[2],
            "None of your devices is in yet: the one pointman init pins here becomes your network's first device"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_machine_lets_a_device_in_with_its_own_key() {
        use p256::ecdsa::SigningKey;
        let machine = SigningKey::from_slice(&[9; 32]).unwrap();
        let machine_fp = signed::fingerprint(&super::super::machine::public_key(&machine)).unwrap();
        let (mac, ipad, twin, phone) =
            (device(1, "Mac"), device(4, "James's iPad"), device(5, "Twin"), device(2, "iPhone"));
        let row = |d: &signed::Device, id: &str, state: &str, by: Value| {
            let on = if d.name == "Mac" { json!(["mac-m4", "nixos"]) } else { json!([]) };
            json!({"id": id, "fingerprint": "", "key": d.key, "name": d.name, "handle": "james", "state": state,
                   "approved_by": by, "kind": "app", "roots_on": on})
        };
        let mut studio = row(&mac, "dev_9", "joined", json!(mac.fingerprint));
        studio["key"] = json!(super::super::machine::public_key(&machine));
        studio["name"] = json!("studio");
        let core = json!({"ws": "ws_1", "devices": [
            row(&mac, "dev_1", "root", Value::Null), row(&ipad, "dev_4", "waiting", Value::Null),
            row(&twin, "dev_5", "waiting", Value::Null), row(&twin, "dev_6", "waiting", Value::Null),
            row(&phone, "dev_2", "joined", json!(mac.fingerprint)), studio]});

        // by name, whatever its case: the join the apps would sign, sorted, signed with the machine's key
        let (path, body, name, fp) = join(&core, "james's ipad", &machine, 1_791_800_000, &"ab".repeat(16)).unwrap();
        assert_eq!(
            (path.as_str(), name.as_str(), fp.as_str()),
            ("/v1/node/devices/dev_4/join", "James's iPad", ipad.fingerprint.as_str())
        );
        let signed = &body["signed"];
        assert_eq!(signed["device"], json!(machine_fp));
        let payload = signed["payload"].as_str().unwrap();
        assert_eq!(
            payload,
            format!(
                r#"{{"device":"{}","key":"{}","name":"James's iPad","nonce":"{}","op":"device.join","ts":1791800000,"ws":"ws_1"}}"#,
                ipad.fingerprint,
                ipad.key,
                "ab".repeat(16)
            )
        );
        let key = super::super::machine::public_key(&machine);
        assert!(signed::signature_checks(&key, payload, signed["signature"].as_str().unwrap()));
        // by fingerprint, however it's written
        let by_fp = join(&core, &ipad.fingerprint.to_lowercase().replace('-', " "), &machine, 1, &"00".repeat(16));
        assert_eq!(by_fp.unwrap().0, "/v1/node/devices/dev_4/join");

        let refused = |which: &str| join(&core, which, &machine, 1, &"00".repeat(16)).unwrap_err().to_string();
        assert_eq!(refused("Mac"), "Mac is your network's first device: it lets the others in, and nothing lets it in");
        assert_eq!(refused("studio"), "that's this machine: one of your devices lets it in (Settings › Devices)");
        assert_eq!(refused("iphone"), "iPhone is in already");
        assert_eq!(refused("Twin"), "2 devices are called Twin: name one by its fingerprint (pointman devices)");
        assert_eq!(refused("nobody"), "no device nobody among your devices: pointman devices list lists them");

        // a second root pinned everywhere isn't let in either; a root on one machine only is (D8B2, 8284 [8667])
        let (mac2, d8) = (device(6, "Mac 2"), device(7, "D8"));
        let mut two = core.clone();
        let list = two["devices"].as_array_mut().unwrap();
        list.push(json!({"id": "dev_6", "key": mac2.key, "name": "Mac 2", "state": "root", "approved_by": null,
                         "roots_on": ["nixos", "mac-m4"]}));
        list.push(json!({"id": "dev_7", "key": d8.key, "name": "D8", "state": "root", "approved_by": null,
                         "roots_on": ["mac-m4"]}));
        let refused = |which: &str| join(&two, which, &machine, 1, &"00".repeat(16)).unwrap_err().to_string();
        assert_eq!(refused("Mac 2"), "Mac 2 is pinned on every machine: nothing lets it in");
        assert_eq!(refused("Mac"), "Mac is pinned on every machine: nothing lets it in");
        assert_eq!(join(&two, "d8", &machine, 1, &"00".repeat(16)).unwrap().0, "/v1/node/devices/dev_7/join");
    }

    #[test]
    fn only_a_device_thats_in_is_pinned_unless_none_is() {
        let (mac, phone, ipad) = (device(1, "Mac"), device(2, "iPhone"), device(4, "iPad"));
        let row = |d: &signed::Device, state: &str| {
            json!({"fingerprint": "", "key": d.key, "name": d.name, "handle": "james", "state": state,
                   "approved_by": null, "roots_on": []})
        };
        let core = json!({"ws": "ws_1", "devices": [row(&mac, "root"), row(&phone, "joined"), row(&ipad, "waiting")]});
        let (ws, got) = pick(&core, &mac.fingerprint.to_lowercase().replace('-', "")).unwrap();
        assert_eq!(
            (ws.as_str(), got.fingerprint.as_str(), got.key.as_str()),
            ("ws_1", mac.fingerprint.as_str(), mac.key.as_str())
        );
        assert_eq!(pick(&core, &phone.fingerprint).unwrap().1.name, "iPhone");
        assert_eq!(
            pick(&core, &ipad.fingerprint).unwrap_err().to_string(),
            format!("iPad ({}) is waiting: let it in from Settings › Devices first", ipad.fingerprint)
        );
        assert!(pick(&core, "1111-2222-3333-4444")
            .unwrap_err()
            .to_string()
            .starts_with("no device 1111-2222-3333-4444"));
        assert!(pick(&core, "123").unwrap_err().to_string().starts_with("a fingerprint is 16 hex characters"));
        // a device is found by its key's fingerprint, never by the one core writes beside it
        let lying = json!({"ws": "ws_1", "devices": [
            {"fingerprint": phone.fingerprint, "key": mac.key, "name": "not it", "state": "root", "approved_by": null},
            {"fingerprint": "0000-0000-0000-0000", "key": phone.key, "name": "iPhone", "state": "joined",
             "approved_by": mac.fingerprint}]});
        assert_eq!(pick(&lying, &phone.fingerprint).unwrap().1.name, "iPhone");
        // none in: the first one pinned starts the network
        let fresh = json!({"ws": "ws_1", "devices": [row(&ipad, "waiting")]});
        assert_eq!(pick(&fresh, &ipad.fingerprint).unwrap().1.name, "iPad");
    }
}
