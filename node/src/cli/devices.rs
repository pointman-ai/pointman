//! `pointman devices list | add | remove` (James, thread 4551 [5364]): your phones and Macs, which of them are
//! in, and which this machine pinned as its roots. A device is trusted here when it's a root here, or joined
//! through signed joins back to one (terminals-signing.md, "One check per device"); core can't add one.

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Args, Subcommand};
use serde_json::Value;

use crate::{config, signed, wakes};

#[derive(Args)]
#[command(after_help = "A device's fingerprint is under Settings › This device on it. One root per machine is \
                        enough: your other devices join from one that's in (Settings › Devices › Let in). What \
                        needs a signature here: pointman allow --require-signed.")]
pub struct DevicesArgs {
    #[command(subcommand)]
    pub cmd: Option<DevicesCmd>,
    /// The allowlist [default: ~/.config/pointman/node-allow.toml]
    #[arg(long, global = true, hide = true)]
    pub allow_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum DevicesCmd {
    /// Your devices as core sees them (in, or waiting to be let in), and the roots pinned here (the default)
    List,
    /// Pin a device here as a root, by the fingerprint it shows: it, and every device let in from it, open
    /// shells, type and answer here
    Add { fingerprint: String },
    /// Unpin a root here
    Remove { fingerprint: String },
}

pub fn run(a: DevicesArgs) -> Result<()> {
    let file = a.allow_file.map(|p| config::expand(&p)).unwrap_or_else(wakes::default_allow_file);
    match a.cmd.unwrap_or(DevicesCmd::List) {
        DevicesCmd::List => {
            let listed = super::board().and_then(|b| b.core(None)).and_then(|c| c.get("/v1/node/devices"));
            for line in list(&file, listed.as_ref().map_err(|e| format!("{e:#}")))? {
                println!("{line}");
            }
        }
        DevicesCmd::Add { fingerprint } => println!("{}", add(&file, &fingerprint)?),
        DevicesCmd::Remove { fingerprint } => println!("{}", remove(&file, &fingerprint)?),
    }
    Ok(())
}

/// Pins the device with this fingerprint among the ones core lists (its fingerprint worked out here, from
/// its key) as a root here; what to say.
pub fn add(file: &Path, fingerprint: &str) -> Result<String> {
    let (ws, device) = super::node::device_from_core(&super::board()?.core(None)?, fingerprint)?;
    let pinned = wakes::pin_device(file, device.clone(), &ws).map_err(anyhow::Error::msg)?;
    Ok(format!(
        "{} (@{}, {}) is a root here, for workspace {ws}: it and the devices let in from it open terminals here \
         ({} root(s) here)",
        device.name,
        device.handle,
        device.fingerprint,
        pinned.len()
    ))
}

pub fn remove(file: &Path, fingerprint: &str) -> Result<String> {
    let left = wakes::unpin_device(file, fingerprint).map_err(anyhow::Error::msg)?;
    Ok(format!(
        "{} is no longer a root here ({} left). To take it out everywhere: Remove, under Settings › Devices on \
         one of your devices",
        signed::normalize(fingerprint),
        left.len()
    ))
}

/// `devices list`: your devices as core sees them (`GET /v1/node/devices`): a root here (pinned in
/// node-allow.toml), a root on other machines, let in by a device that's in, or waiting. Then any pinned here
/// that core no longer lists (a retired key: remove it), and what needs a signature.
pub fn list(file: &Path, listed: Result<&Value, String>) -> Result<Vec<String>> {
    let allow = wakes::Allow::load(file).map_err(anyhow::Error::msg)?;
    let pinned = |fp: &str| allow.devices.iter().any(|d| signed::normalize(&d.fingerprint) == fp);
    let mut lines = vec!["Your devices:".to_string()];
    let mut known = Vec::new();
    match &listed {
        Ok(got) => {
            // each one's fingerprint from its key, as `add` works it out
            let devices: Vec<(String, &Value)> = got["devices"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|d| Some((signed::fingerprint(d["key"].as_str().unwrap_or_default()).ok()?, d)))
                .collect();
            let name_of = |fp: &str| {
                let fp = signed::normalize(fp);
                devices.iter().find(|(f, _)| *f == fp).and_then(|(_, d)| d["name"].as_str()).map_or(fp, str::to_string)
            };
            for (fp, d) in &devices {
                let (name, handle) = (d["name"].as_str().unwrap_or("a device"), d["handle"].as_str().unwrap_or(""));
                let roots_on: Vec<&str> = d["roots_on"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                // a root can be let in too: then it's trusted beyond where it's pinned (thread 8284 [8315])
                let by = d["approved_by"].as_str().map(name_of);
                let state = match (pinned(fp), d["state"].as_str(), &by) {
                    (true, _, None) => "in: a root here".to_string(),
                    (true, _, Some(by)) => format!("in: a root here, let in by {by}"),
                    (false, Some("root"), _) => {
                        let on = if roots_on.is_empty() { "another machine".to_string() } else { roots_on.join(", ") };
                        match &by {
                            Some(by) => format!("in: a root on {on}, let in by {by}"),
                            None => format!(
                                "in: a root on {on} only, until it's let in from another device (Settings › Devices)"
                            ),
                        }
                    }
                    (false, Some("joined"), Some(by)) => format!("in: let in by {by}"),
                    (false, Some("joined"), None) => "in: joined".to_string(),
                    _ => "waiting: let it in from a device that's in (Settings › Devices)".to_string(),
                };
                lines.push(format!("  {fp}  {name} (@{handle})  {state}"));
                known.push(fp.clone());
            }
            if known.is_empty() {
                lines.push("  (core lists none: a device's app adds it once it's paired)".into());
            }
        }
        Err(e) => lines.push(format!("  (core didn't list your devices: {e})")),
    }
    for d in allow.devices.iter().filter(|d| !known.contains(&signed::normalize(&d.fingerprint))) {
        let fp = signed::normalize(&d.fingerprint);
        let why = if listed.is_ok() {
            format!("a root here, but core no longer has it: pointman devices remove {fp}")
        } else {
            "a root here".to_string()
        };
        lines.push(format!("  {fp}  {} (@{})  {why}", d.name, d.handle));
    }
    if allow.devices.is_empty() && !known.is_empty() {
        lines.push("No root here yet: pointman devices add <fingerprint> pins one, and the rest join from it".into());
    }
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
    fn list_shows_who_is_in_beside_the_roots_here() {
        let dir = std::env::temp_dir().join(format!("pm-devices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("allow.toml");
        let (mac, phone, ipad) = (device(1, "Mac"), device(2, "iPhone"), device(4, "iPad"));
        let (laptop, studio, old) = (device(5, "Laptop"), device(6, "Studio"), device(3, "Mac (old key)"));
        let row = |d: &signed::Device, state: &str, by: Value, on: Value| {
            json!({"fingerprint": d.fingerprint, "key": d.key, "name": d.name, "handle": "james",
                   "state": state, "approved_by": by, "roots_on": on})
        };
        let core = json!({"ws": "ws_1", "devices": [
            // core's heartbeat hasn't listed it yet: pinned here, it's a root here all the same
            row(&mac, "waiting", Value::Null, json!([])),
            // approved_by as core writes it, lower case: named by the key's fingerprint
            row(&phone, "joined", json!(mac.fingerprint.to_lowercase()), json!([])),
            row(&laptop, "root", Value::Null, json!(["studio", "nixos"])),
            // two roots that let each other in
            row(&studio, "root", json!(phone.fingerprint), json!(["studio"])),
            // core's fingerprint is never the one used: the key's is
            {"fingerprint": "0000-0000-0000-0000", "key": ipad.key, "name": "iPad", "handle": "james",
             "state": "waiting", "approved_by": null, "roots_on": []}]});

        // nothing pinned here yet: how to pin one
        let lines = list(&file, Ok(&core)).unwrap();
        assert_eq!(
            lines[1],
            format!(
                "  {}  Mac (@james)  waiting: let it in from a device that's in (Settings › Devices)",
                mac.fingerprint
            )
        );
        assert_eq!(
            lines[6],
            "No root here yet: pointman devices add <fingerprint> pins one, and the rest join from it"
        );

        wakes::pin_device(&file, mac.clone(), "ws_1").unwrap();
        wakes::pin_device(&file, old.clone(), "ws_1").unwrap();
        let lines = list(&file, Ok(&core)).unwrap();
        assert_eq!(
            lines,
            [
                "Your devices:".to_string(),
                format!("  {}  Mac (@james)  in: a root here", mac.fingerprint),
                format!("  {}  iPhone (@james)  in: let in by Mac", phone.fingerprint),
                format!(
                    "  {}  Laptop (@james)  in: a root on studio, nixos only, until it's let in from another device \
                     (Settings › Devices)",
                    laptop.fingerprint
                ),
                format!("  {}  Studio (@james)  in: a root on studio, let in by iPhone", studio.fingerprint),
                format!("  {}  iPad (@james)  waiting: let it in from a device that's in (Settings › Devices)", ipad.fingerprint),
                format!(
                    "  {0}  Mac (old key) (@james)  a root here, but core no longer has it: pointman devices remove {0}",
                    old.fingerprint
                ),
                "signed by one of your devices that's in: shell, keys, answer".to_string(),
            ]
        );

        // core not reached: only the roots here, nothing called retired
        let lines = list(&file, Err("offline".into())).unwrap();
        assert_eq!(lines[1], "  (core didn't list your devices: offline)");
        assert_eq!(lines[2], format!("  {}  Mac (@james)  a root here", mac.fingerprint));
        assert!(!lines.iter().any(|l| l.contains("no longer")), "{lines:?}");

        assert!(remove(&file, &old.fingerprint.to_lowercase()).unwrap().contains("(1 left)"));
        assert!(remove(&file, &old.fingerprint).unwrap_err().to_string().contains("no device"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
