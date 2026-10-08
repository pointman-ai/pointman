//! `pointman devices list | add | remove` (James, thread 4551 [5364]): your phones and Macs, and which of
//! them this machine trusts to open terminals and answer questions here. A device is trusted only at the
//! machine itself (pinned in node-allow.toml, terminals-signing.md), never by core.

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Args, Subcommand};
use serde_json::Value;

use crate::{config, signed, wakes};

#[derive(Args)]
#[command(after_help = "A device's fingerprint is under Settings › This device on it. What needs a trusted \
                        device's signature here: pointman allow --require-signed.")]
pub struct DevicesArgs {
    #[command(subcommand)]
    pub cmd: Option<DevicesCmd>,
    /// The allowlist [default: ~/.config/message-board/node-allow.toml]
    #[arg(long, global = true, hide = true)]
    pub allow_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum DevicesCmd {
    /// Your devices core knows, and which of them this machine trusts (the default)
    List,
    /// Trust a device here, by the fingerprint it shows: what it signs opens shells, types and answers here
    Add { fingerprint: String },
    /// Stop trusting a device here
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

/// Trusts the device with this fingerprint among the ones core lists (its fingerprint worked out here,
/// from its key); what to say.
pub fn add(file: &Path, fingerprint: &str) -> Result<String> {
    let (ws, device) = super::node::device_from_core(&super::board()?.core(None)?, fingerprint)?;
    let pinned = wakes::pin_device(file, device.clone(), &ws).map_err(anyhow::Error::msg)?;
    Ok(format!(
        "trusted {} (@{}, {}) here, for workspace {ws}: {} device(s) trusted here",
        device.name,
        device.handle,
        device.fingerprint,
        pinned.len()
    ))
}

pub fn remove(file: &Path, fingerprint: &str) -> Result<String> {
    let left = wakes::unpin_device(file, fingerprint).map_err(anyhow::Error::msg)?;
    Ok(format!("no longer trusted here: {} ({} device(s) left)", signed::normalize(fingerprint), left.len()))
}

/// `devices list`: each device core lists (`GET /v1/node/devices`) and whether it's trusted here, then
/// any trusted here that core no longer lists (a retired key: remove it), then what needs a signature.
pub fn list(file: &Path, listed: Result<&Value, String>) -> Result<Vec<String>> {
    let allow = wakes::Allow::load(file).map_err(anyhow::Error::msg)?;
    let trusted = |fp: &str| allow.devices.iter().any(|d| signed::normalize(&d.fingerprint) == fp);
    let mut lines = Vec::new();
    let mut known = Vec::new();
    match &listed {
        Ok(got) => {
            for d in got["devices"].as_array().map(Vec::as_slice).unwrap_or_default() {
                // its fingerprint from its key, as `add` works it out
                let Ok(fp) = signed::fingerprint(d["key"].as_str().unwrap_or_default()) else { continue };
                let (name, handle) = (d["name"].as_str().unwrap_or("a device"), d["handle"].as_str().unwrap_or(""));
                let here = if trusted(&fp) {
                    "trusted here".to_string()
                } else {
                    format!("not here: pointman devices add {fp}")
                };
                lines.push(format!("  {fp}  {name} (@{handle})  {here}"));
                known.push(fp);
            }
            if known.is_empty() {
                lines.push("  (core lists none: a device's app adds it once it's paired)".into());
            }
        }
        Err(e) => lines.push(format!("  (core didn't list your devices: {e})")),
    }
    for d in allow.devices.iter().filter(|d| !known.contains(&signed::normalize(&d.fingerprint))) {
        let fp = signed::normalize(&d.fingerprint);
        let why = if listed.is_ok() { "trusted here, but core no longer has it" } else { "trusted here" };
        let hint = if listed.is_ok() { format!(": pointman devices remove {fp}") } else { String::new() };
        lines.push(format!("  {fp}  {} (@{})  {why}{hint}", d.name, d.handle));
    }
    let need: Vec<&str> = signed::SIGNABLE.iter().copied().filter(|w| allow.requires(w)).collect();
    lines.push(format!(
        "signed by a trusted device here: {}",
        if need.is_empty() { "nothing".to_string() } else { need.join(", ") }
    ));
    lines.insert(0, "Your devices:".into());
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
            added_by: None,
        }
    }

    #[test]
    fn list_shows_what_core_has_beside_what_is_trusted_here() {
        let dir = std::env::temp_dir().join(format!("pm-devices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("allow.toml");
        let (mac, phone, old) = (device(1, "Mac"), device(2, "iPhone"), device(3, "Mac (old key)"));
        wakes::pin_device(&file, mac.clone(), "ws_1").unwrap();
        wakes::pin_device(&file, old.clone(), "ws_1").unwrap();
        let core = json!({"ws": "ws_1", "devices": [
            {"fingerprint": mac.fingerprint, "key": mac.key, "name": "Mac", "handle": "james"},
            // core's fingerprint is never the one used: the key's is
            {"fingerprint": "0000-0000-0000-0000", "key": phone.key, "name": "iPhone", "handle": "james"}]});
        let lines = list(&file, Ok(&core)).unwrap();
        assert_eq!(lines[0], "Your devices:");
        assert_eq!(lines[1], format!("  {}  Mac (@james)  trusted here", mac.fingerprint));
        assert_eq!(lines[2], format!("  {0}  iPhone (@james)  not here: pointman devices add {0}", phone.fingerprint));
        assert_eq!(
            lines[3],
            format!(
                "  {0}  Mac (old key) (@james)  trusted here, but core no longer has it: pointman devices remove {0}",
                old.fingerprint
            )
        );
        assert_eq!(lines[4], "signed by a trusted device here: shell, keys, answer");

        // core not reached: only what's trusted here, nothing called retired
        let lines = list(&file, Err("offline".into())).unwrap();
        assert_eq!(lines[1], "  (core didn't list your devices: offline)");
        assert_eq!(lines[2], format!("  {}  Mac (@james)  trusted here", mac.fingerprint));
        assert!(!lines.iter().any(|l| l.contains("no longer")), "{lines:?}");

        assert!(remove(&file, &old.fingerprint.to_lowercase()).unwrap().contains("1 device(s) left"));
        assert!(remove(&file, &old.fingerprint).unwrap_err().to_string().contains("no device"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
