//! `pointman machine list | rename | approve | reject | fingerprint` (MB-191): the computers agent
//! sessions run on, and their keys for secrets, as `mb machine` does. All but `fingerprint` ask core as
//! this machine's person (agent.toml's `admin_token`); `fingerprint` reads this machine's own key.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::api::{self, Core};
use super::health::encode;

pub fn list(core: &Core) -> Result<()> {
    let ws = api::workspace(core)?;
    let machines = core.get("/v1/admin/machines")?;
    let keys = core.get(&format!("/v1/workspaces/{ws}/machines"))?;
    for line in list_lines(as_list(&machines), as_list(&keys), &local_day_time) {
        println!("{line}");
    }
    Ok(())
}

fn list_lines(machines: &[Value], keys: &[Value], when: &dyn Fn(f64) -> String) -> Vec<String> {
    let mut keys: Vec<&Value> = keys.iter().collect();
    let mut out = vec![];
    for m in machines {
        let name = m["name"].as_str().unwrap_or("");
        let seen = m["seen"].as_f64().filter(|t| *t > 0.0).map(when).unwrap_or_else(|| "never".into());
        let k = keys.iter().position(|k| k["machine"] == name).map(|i| keys.remove(i));
        out.push(format!(
            "{name:<24} {} session(s), last seen {seen}{}",
            m["sessions"].as_i64().unwrap_or(0),
            key_line(k)
        ));
    }
    for k in keys {
        out.push(format!("{:<24} no sessions yet{}", k["machine"].as_str().unwrap_or(""), key_line(Some(k))));
    }
    out
}

fn key_line(k: Option<&Value>) -> String {
    let Some(k) = k else { return String::new() };
    let fp = k["fingerprint"].as_str().unwrap_or("?");
    match k["status"].as_str().unwrap_or("") {
        "approved" => format!(", key {fp} approved"),
        "pending" => format!(", key {fp} WAITING FOR APPROVAL"),
        "changed" => format!(", sent a new key {fp} (approved: {})", k["approved_fingerprint"].as_str().unwrap_or("?")),
        "rejected" => format!(", key {fp} turned down"),
        other => format!(", key {fp} {other}"),
    }
}

pub fn approve(core: &Core, name: &str, fingerprint: Option<&str>) -> Result<()> {
    let Some(fp) = fingerprint else {
        bail!(
            "compare {name}'s fingerprint with what it shows (`pointman machine fingerprint` there), then: \
             pointman machine approve {name} --fingerprint <it>"
        )
    };
    let ws = api::workspace(core)?;
    let k =
        core.post(&format!("/v1/workspaces/{ws}/machines/{}/approve", encode(name)), &json!({"fingerprint": fp}))?;
    println!("Approved {name} ({}): secrets can be sealed to it now.", k["fingerprint"].as_str().unwrap_or(fp));
    Ok(())
}

pub fn reject(core: &Core, name: &str) -> Result<()> {
    let ws = api::workspace(core)?;
    core.post(&format!("/v1/workspaces/{ws}/machines/{}/reject", encode(name)), &json!({}))?;
    println!("Turned down the key {name} sent: nothing is sealed to it.");
    Ok(())
}

pub fn rename(core: &Core, old: &str, new: &str) -> Result<()> {
    let got = core.post("/v1/admin/machines/rename", &json!({"old": old, "new": new}))?;
    println!(
        "{old} is now {new:?} ({} session(s)). Its agent must report under that name too:\n  name = \"{new}\" in \
         its agent.toml, then restart its node (pointman node restart).",
        got["renamed"].as_i64().unwrap_or(0)
    );
    Ok(())
}

/// This machine's key for secrets, as a fingerprint to compare with what the apps show. Never makes one.
pub fn fingerprint(key_file: &Path) -> Result<()> {
    if !key_file.exists() {
        bail!("no key yet at {}: its node makes one when it starts", key_file.display());
    }
    let key = pointman_vault::MachineKey::load(key_file).map_err(|e| anyhow!("{e}"))?;
    println!("{}", pointman_vault::fingerprint(&key.public_key()).map_err(|e| anyhow!("{e}"))?);
    Ok(())
}

fn as_list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Seconds since 1970 as this machine's local `YYYY-MM-DD HH:MM`.
fn local_day_time(t: f64) -> String {
    let t = t as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return "?".into();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machines_and_their_keys() {
        let machines = json!([
            {"name": "studio", "sessions": 12, "seen": 1000.0},
            {"name": "laptop", "sessions": 0, "seen": null}
        ]);
        let keys = json!([
            {"machine": "studio", "status": "approved", "fingerprint": "AAAA-BBBB"},
            {"machine": "nixos", "status": "pending", "fingerprint": "CCCC-DDDD"},
            {"machine": "old", "status": "changed", "fingerprint": "EEEE", "approved_fingerprint": "FFFF"},
            {"machine": "gone", "status": "rejected", "fingerprint": "9999"}
        ]);
        let got = list_lines(as_list(&machines), as_list(&keys), &|t| format!("t{t}"));
        assert_eq!(
            got,
            [
                format!("{:<24} 12 session(s), last seen t1000, key AAAA-BBBB approved", "studio"),
                format!("{:<24} 0 session(s), last seen never", "laptop"),
                format!("{:<24} no sessions yet, key CCCC-DDDD WAITING FOR APPROVAL", "nixos"),
                format!("{:<24} no sessions yet, sent a new key EEEE (approved: FFFF)", "old"),
                format!("{:<24} no sessions yet, key 9999 turned down", "gone"),
            ]
        );
    }

    #[test]
    fn no_key_no_fingerprint_and_none_made() {
        let missing = std::env::temp_dir().join(format!("pointman-nokey-{}", std::process::id()));
        assert!(fingerprint(&missing).is_err());
        assert!(!missing.exists());
    }
}
