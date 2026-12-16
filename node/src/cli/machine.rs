//! `pointman machine list | approve | reject | fingerprint | key` (MB-191): the computers agent sessions run
//! on, and their keys for secrets, as `mb machine` does. `list`, `approve` and `reject` ask core as this
//! machine's person, once they approve it on their device; `fingerprint` reads this machine's key for secrets.
//! `key` is its signing key, root's alone (thread 8284 [8608]).

use std::io::Write;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use p256::ecdsa::SigningKey;
use serde_json::{json, Value};

use super::api::Card;
use super::typed;
use crate::{config, signed};

/// Each of the workspace's nodes (this machine's token) with its key's state (yours).
pub fn list(board: &super::Board) -> Result<()> {
    let ws = json!({"id": board.workspace()?});
    let req = json!({"workspace": ws, "page": {"limit": 200}});
    let nodes = typed::every(&board.core(None)?, "NodeService.ListNodes", req.clone(), "nodes")?;
    let card = Card::new("List the workspace's machines and their keys for secrets", 1)
        .route("GET", "/v1/workspaces/{ws}/machines");
    let keys = typed::every(&board.as_person(card)?, "MachineService.ListMachines", req, "machines")?;
    for line in list_lines(&nodes, &keys) {
        println!("{line}");
    }
    Ok(())
}

fn list_lines(nodes: &[Value], keys: &[Value]) -> Vec<String> {
    let mut keys: Vec<&Value> = keys.iter().collect();
    let mut out = vec![];
    for n in nodes {
        let name = n["name"].as_str().unwrap_or("");
        let k = keys.iter().position(|k| k["name"] == name).map(|i| keys.remove(i));
        out.push(format!("{name:<24} {}{}", if n["online"] == true { "online" } else { "offline" }, key_line(k)));
    }
    for k in keys {
        out.push(format!("{:<24} no node{}", k["name"].as_str().unwrap_or(""), key_line(Some(k))));
    }
    out
}

fn key_line(k: Option<&Value>) -> String {
    let Some(k) = k else { return String::new() };
    let fp = k["fingerprint"].as_str().unwrap_or("?");
    match k["state"].as_str().unwrap_or("") {
        "STATE_APPROVED" => format!(", key {fp} approved"),
        "STATE_PENDING" => format!(", key {fp} WAITING FOR APPROVAL"),
        "STATE_CHANGED" => {
            format!(", sent a new key {fp} (approved: {})", k["approvedFingerprint"].as_str().unwrap_or("?"))
        }
        "STATE_REJECTED" => format!(", key {fp} turned down"),
        other => format!(", key {fp} {}", other.trim_start_matches("STATE_").to_lowercase()),
    }
}

pub fn approve(name: &str, fingerprint: Option<&str>) -> Result<()> {
    let Some(fp) = fingerprint else {
        bail!(
            "compare {name}'s fingerprint with what it shows (`pointman machine fingerprint` there), then: \
             pointman machine approve {name} --fingerprint <it>"
        )
    };
    let card = Card::new(format!("Approve {name}'s key {fp}, so secrets can be sealed to it"), 1)
        .route("POST", "/v1/workspaces/{ws}/machines/{machine}:approve");
    let core = super::board()?.as_person(card)?;
    let req = json!({"machine": {"name": name}, "fingerprint": fp});
    let k = typed::call(&core, "MachineService.ApproveMachine", req)?;
    let fp = k["machine"]["fingerprint"].as_str().unwrap_or(fp);
    println!("Approved {name} ({fp}): secrets can be sealed to it now.");
    Ok(())
}

pub fn reject(name: &str) -> Result<()> {
    let card = Card::new(format!("Turn down the key {name} sent"), 1)
        .route("POST", "/v1/workspaces/{ws}/machines/{machine}:reject");
    let core = super::board()?.as_person(card)?;
    typed::call(&core, "MachineService.RejectMachine", json!({"machine": {"name": name}}))?;
    println!("Turned down the key {name} sent: nothing is sealed to it.");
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

// ------------------------------------------------------------------------- the machine's signing key

/// Where the machine's signing key is kept, where only root reads it (terminals-signing.md, "Machines in the
/// network"). Agents run as the person, so they can neither read it nor sign with it.
pub fn sign_key_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/Pointman/machine-sign.key")
    } else {
        PathBuf::from("/etc/pointman/machine-sign.key")
    }
}

/// Run as root, by sudo: the machine's key is root's. The node's config and token are still the person's, so
/// HOME is theirs again (sudo may give root's).
#[cfg(unix)]
pub fn as_root(what: &str) -> Result<()> {
    // SAFETY: geteuid has no preconditions
    if unsafe { libc::geteuid() } != 0 {
        let again = super::sudo_pointman(what.strip_prefix("pointman ").unwrap_or(what));
        bail!("{what} signs with this machine's own key, which only root reads: run it with sudo ({again})");
    }
    if let Some(user) = std::env::var("SUDO_USER").ok().filter(|u| !u.is_empty() && u != "root") {
        let home = home_of(&user).ok_or_else(|| anyhow!("no home folder for {user}"))?;
        std::env::set_var("HOME", home);
    }
    Ok(())
}

/// Windows: the machine's own key isn't there yet (MB-358).
#[cfg(windows)]
pub fn as_root(what: &str) -> Result<()> {
    bail!("{what}: {}", crate::compat::not_yet("this machine's own key"))
}

/// A user's home folder, from the password database.
#[cfg(unix)]
pub(crate) fn home_of(user: &str) -> Option<PathBuf> {
    let name = std::ffi::CString::new(user).ok()?;
    // SAFETY: getpwnam_r writes only into `pw` and `buf`, which outlive the call; pw_dir points into `buf`
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 16 * 1024];
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe { libc::getpwnam_r(name.as_ptr(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() || pw.pw_dir.is_null() {
        return None;
    }
    let dir = unsafe { std::ffi::CStr::from_ptr(pw.pw_dir) };
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes())))
}

/// Windows: no password database to read yet (MB-358).
#[cfg(windows)]
pub(crate) fn home_of(_user: &str) -> Option<PathBuf> {
    None
}

/// The machine's signing key, a P-256 key kept as base64 of its 32 secret bytes: the one at `path`, or with
/// `make`, a new one written there (0600; its folder made if need be). Never replaced: the joins it signed
/// would go with it. True when it was made now.
#[cfg(unix)]
pub fn sign_key(path: &Path, make: bool) -> Result<(SigningKey, bool)> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let sk =
                B64.decode(text.trim()).ok().and_then(|b| SigningKey::from_slice(&b).ok()).ok_or_else(|| {
                    anyhow!("{} isn't a machine key (base64 of a P-256 key's 32 bytes)", path.display())
                })?;
            Ok((sk, false))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && make => {
            let sk = <SigningKey as p256::elliptic_curve::Generate>::generate();
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
            }
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .with_context(|| format!("writing {}", path.display()))?;
            f.write_all(format!("{}\n", B64.encode(sk.to_bytes())).as_bytes())?;
            Ok((sk, true))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("no machine key at {}: {} makes it", path.display(), super::sudo_pointman("machine key"))
        }
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Windows: the machine's key is root's and 0600, which isn't there yet (MB-361).
#[cfg(windows)]
pub fn sign_key(path: &Path, _make: bool) -> Result<(SigningKey, bool)> {
    bail!("{}", crate::compat::not_yet(&format!("this machine's key ({})", path.display())))
}

/// A signing key's public half, as devices' keys are written: base64 of the uncompressed point.
pub fn public_key(sk: &SigningKey) -> String {
    B64.encode(sk.verifying_key().to_sec1_point(false).as_bytes())
}

/// `sudo pointman machine key`: this machine's signing key, made once, and registered as one of its owner's
/// devices (`POST /v1/node/devices`, as the node), to be let in like any device. Once it's in, `sudo pointman
/// devices add` lets your devices in from here.
pub fn key(path: &Path) -> Result<()> {
    as_root("pointman machine key")?;
    let (sk, made) = sign_key(path, true)?;
    let key = public_key(&sk);
    let fp = signed::fingerprint(&key).map_err(anyhow::Error::msg)?;
    let machine = config::load(&config::Overrides::default())?.machine;
    let d = super::board()?.core(None)?.post("/v1/node/devices", &json!({"name": machine, "key": key}))?;
    println!("{} {machine}'s key, {}: {fp}", if made { "Made" } else { "Kept" }, path.display());
    if super::devices::is_in(&d) {
        println!("{machine} is in: it lets your devices in with {}", super::sudo_pointman("devices add <device>"));
    } else {
        println!(
            "{machine} waits to be let in: Let it in from one of your devices (Settings › Devices) once it shows {fp}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machines_and_their_keys() {
        // ListNodes' nodes and ListMachines' machines
        let nodes = [json!({"name": "studio", "online": true}), json!({"name": "laptop"})];
        let keys = [
            json!({"name": "studio", "state": "STATE_APPROVED", "fingerprint": "AAAA-BBBB"}),
            json!({"name": "nixos", "state": "STATE_PENDING", "fingerprint": "CCCC-DDDD"}),
            json!({"name": "old", "state": "STATE_CHANGED", "fingerprint": "EEEE", "approvedFingerprint": "FFFF"}),
            json!({"name": "gone", "state": "STATE_REJECTED", "fingerprint": "9999"}),
        ];
        let got = list_lines(&nodes, &keys);
        assert_eq!(
            got,
            [
                format!("{:<24} online, key AAAA-BBBB approved", "studio"),
                format!("{:<24} offline", "laptop"),
                format!("{:<24} no node, key CCCC-DDDD WAITING FOR APPROVAL", "nixos"),
                format!("{:<24} no node, sent a new key EEEE (approved: FFFF)", "old"),
                format!("{:<24} no node, key 9999 turned down", "gone"),
            ]
        );
    }

    #[test]
    fn no_key_no_fingerprint_and_none_made() {
        let missing = std::env::temp_dir().join(format!("pointman-nokey-{}", std::process::id()));
        assert!(fingerprint(&missing).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn the_signing_key_is_made_once_root_only_and_never_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pointman-signkey-{}", std::process::id()));
        let path = dir.join("Pointman/machine-sign.key");
        let _ = std::fs::remove_dir_all(&dir);
        // not made unless asked
        let err = sign_key(&path, false).unwrap_err().to_string();
        assert!(err.starts_with("no machine key at") && err.ends_with(&format!("{} makes it", super::super::sudo_pointman("machine key"))), "{err}");
        assert!(!path.exists());
        let (sk, made) = sign_key(&path, true).unwrap();
        assert!(made);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // the same key every time after
        let (again, made) = sign_key(&path, true).unwrap();
        assert!(!made);
        assert_eq!(public_key(&again), public_key(&sk));
        assert_eq!(B64.decode(public_key(&sk)).unwrap().len(), 65);
        assert!(signed::fingerprint(&public_key(&sk)).is_ok());
        // a file that isn't a key is said so, never written over
        std::fs::write(&path, "nope\n").unwrap();
        assert!(sign_key(&path, true).unwrap_err().to_string().contains("isn't a machine key"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nope\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn signing_needs_root() {
        // SAFETY: geteuid has no preconditions
        if unsafe { libc::geteuid() } == 0 {
            return; // a suite run as root has nothing to refuse
        }
        let err = as_root("pointman devices add").unwrap_err().to_string();
        assert_eq!(
            err,
            format!(
                "pointman devices add signs with this machine's own key, which only root reads: run it with sudo ({})",
                super::super::sudo_pointman("devices add")
            )
        );
    }
}
