//! A Linux machine's (MB-781): a logind `sleep:idle` block inhibitor, held by a `systemd-inhibit` child whose
//! command reads the node's pipe, so it ends (and logind lets go) when the node does, however it stops: its pipe's
//! end closes. The power source from /sys/class/power_supply; who else holds it awake from `systemd-inhibit
//! --list`. A user's node needs no root; one run as a system service needs a polkit rule, which a refusal names.

use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::{decide, Kind, REASON};

/// What the lock holds off, as logind names it.
const WHAT: &str = "sleep:idle";
/// Who it says holds it.
const WHO: &str = "Pointman";
/// How long a refusal takes to show: `systemd-inhibit` exits at once when logind says no.
const SETTLE: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct Logind {
    next: AtomicU64,
    held: Mutex<HashMap<u64, Child>>,
}

impl super::Power for Logind {
    fn name(&self, kind: Kind) -> Option<&'static str> {
        // logind has no lock for the display alone: a desktop's own settings blank it
        (kind == Kind::System).then_some(WHAT)
    }

    fn hold(&self, kind: Kind) -> Result<u64, String> {
        if kind != Kind::System {
            return Err("logind has no lock for the display".into());
        }
        let mut child = Command::new("systemd-inhibit")
            .args([&format!("--what={WHAT}"), &format!("--who={WHO}"), &format!("--why={REASON}"), "--mode=block"])
            // reads the node's pipe until it closes: when the node stops, so does it, and logind lets go
            .arg("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("systemd-inhibit didn't start ({e}): is this machine run by systemd?"))?;
        std::thread::sleep(SETTLE);
        if let Ok(Some(status)) = child.try_wait() {
            let mut said = String::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_string(&mut said);
            }
            let said = said.trim();
            let rule = if said.contains("denied") || said.contains("Access") {
                " (a node run as a system service needs a polkit rule allowing org.freedesktop.login1.inhibit-block-sleep \
                 and inhibit-block-idle)"
            } else {
                ""
            };
            return Err(format!(
                "logind refused the {WHAT} lock ({status}): {}{rule}",
                if said.is_empty() { "no reason given" } else { said }
            ));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.held.lock().unwrap().insert(id, child);
        Ok(id)
    }

    fn release(&self, id: u64) {
        let Some(mut child) = self.held.lock().unwrap().remove(&id) else { return };
        drop(child.stdin.take()); // cat sees its end and stops; systemd-inhibit lets go as it does
        let _ = child.kill();
        let _ = child.wait();
    }

    fn source(&self) -> decide::Power {
        power_supply(std::path::Path::new("/sys/class/power_supply"))
    }

    fn others(&self) -> Vec<String> {
        let args = ["--json=short", "call", "org.freedesktop.login1", "/org/freedesktop/login1"];
        let call = ["org.freedesktop.login1.Manager", "ListInhibitors"];
        let Ok(out) = Command::new("busctl").args(args).args(call).output() else { return vec![] };
        others(&String::from_utf8_lossy(&out.stdout))
    }

    fn hint(&self) -> Option<String> {
        Some(
            "closing the lid isn't held off by any lock: logind's HandleLidSwitch decides (NixOS: \
             services.logind.settings.Login.HandleLidSwitch)"
                .into(),
        )
    }
}

impl Drop for Logind {
    fn drop(&mut self) {
        let ids: Vec<u64> = self.held.lock().map(|h| h.keys().copied().collect()).unwrap_or_default();
        for id in ids {
            super::Power::release(self, id);
        }
    }
}

/// On battery and its charge, from the kernel's power supplies: a `Mains` one online is on power; else a
/// `Battery` one discharging is on battery.
pub fn power_supply(dir: &std::path::Path) -> decide::Power {
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let (mut mains, mut battery, mut percent) = (false, false, None);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        match read(p.join("type")).as_str() {
            "Mains" | "USB" if read(p.join("online")) == "1" => mains = true,
            "Battery" => {
                percent = read(p.join("capacity")).parse::<u32>().ok().or(percent);
                battery |= read(p.join("status")) == "Discharging";
            }
            _ => {}
        }
    }
    decide::Power { battery: battery && !mains, percent, low_power: false }
}

/// Who holds a block on sleep or idle, but this node: logind's ListInhibitors as `busctl --json=short` gives it,
/// `{"type": "a(ssssuu)", "data": [[[what, who, why, mode, uid, pid], …]]}` (`systemd-inhibit --list`'s rows).
pub fn others(json: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let mut out = vec![];
    for row in v["data"][0].as_array().into_iter().flatten() {
        let (what, who, mode) = (row[0].as_str().unwrap_or(""), row[1].as_str().unwrap_or(""), row[3].as_str());
        let holds = what.split(':').any(|w| w == "sleep" || w == "idle");
        if mode == Some("block") && holds && who != WHO && !who.is_empty() && !out.iter().any(|o| o == who) {
            out.push(who.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_power_supplies_say_power_or_battery() {
        let d = std::env::temp_dir().join(format!("pm-awake-ps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let put = |name: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(d.join(name)).unwrap();
            for (f, v) in files {
                std::fs::write(d.join(name).join(f), format!("{v}\n")).unwrap();
            }
        };
        assert_eq!(power_supply(&d), decide::Power::default(), "none: on power");
        put("BAT0", &[("type", "Battery"), ("capacity", "42"), ("status", "Discharging")]);
        put("AC", &[("type", "Mains"), ("online", "0")]);
        assert_eq!(power_supply(&d), decide::Power { battery: true, percent: Some(42), low_power: false });
        put("AC", &[("type", "Mains"), ("online", "1")]);
        assert_eq!(power_supply(&d), decide::Power { battery: false, percent: Some(42), low_power: false });
    }

    #[test]
    fn others_are_who_blocks_sleep_or_idle() {
        let json = r#"{"type":"a(ssssuu)","data":[[
            ["sleep","GNOME Shell","GNOME needs to lock the screen","delay",1000,2211],
            ["sleep:idle","Pointman","Pointman's node","block",1000,9001],
            ["shutdown","Unattended Upgrades","Stop ongoing upgrade","block",0,1300],
            ["idle","Steam","Steam is downloading","block",1000,4400],
            ["handle-lid-switch:sleep","Steam","again","block",1000,4401]
        ]]}"#;
        assert_eq!(others(json), ["Steam"]);
        assert_eq!(others("not json"), Vec::<String>::new());
    }
}
