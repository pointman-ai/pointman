//! systemd's lingering for the node's user, on Linux (MB-1189): with it off, systemd stops the user's services
//! once their last session ends, and starts them only at their next login. On 21 Dec nixos's node was down four
//! hours after the out-of-memory killer ended its user's session with `Linger=no`.
//!
//! - **Turned on** by `pointman node service install`, `pointman upgrade` and node/packaging/install-linux.sh:
//!   `loginctl enable-linger` (never sudo; `--no-ask-password`, so nothing waits on a password prompt).
//! - **Refused** (polkit asks for an admin) or **declared** (NixOS): [`fix`] says what the person must do.
//! - **Node health:** part `linger`, `failing` while it's off, with that fix. Only for a node systemd runs.

use std::time::Duration;

use super::common::{Part, RunError, Runner};

pub const PART: &str = "linger";
/// The longest loginctl may take.
const RUN_FOR: Duration = Duration::from_secs(10);

/// Whether this is NixOS, where lingering is declared in the system's configuration.
pub fn nixos() -> bool {
    std::path::Path::new("/etc/NIXOS").exists()
}

/// What the person must do to turn lingering on for `user`, when the node can't.
pub fn fix(user: &str, nixos: bool) -> String {
    if nixos {
        format!("set users.users.{user}.linger = true; in this machine's NixOS configuration, then sudo nixos-rebuild switch")
    } else {
        format!("run sudo loginctl enable-linger {user} once")
    }
}

/// `loginctl show-user <uid> -p Linger --value`'s answer: whether it's on.
pub fn is_on(stdout: &str) -> bool {
    stdout.trim() == "yes"
}

/// Part `linger`: ok while it's on, failing with [`fix`] while it's off; None where there's no loginctl.
pub fn part(runner: &dyn Runner, uid: u32, user: &str, nixos: bool) -> Option<Part> {
    let p = Part::new(PART, "service").name("systemd lingering");
    let argv: Vec<String> =
        ["loginctl", "show-user", &uid.to_string(), "-p", "Linger", "--value"].iter().map(|s| s.to_string()).collect();
    Some(match runner.run(&argv, None, RUN_FOR) {
        Err(RunError::Failed(_)) => return None,
        Ok(r) if r.ok() && is_on(&r.stdout) => p.why(Some("on: the node runs without anyone logged in".into())),
        Ok(r) if r.ok() => p.state("failing").why(Some(format!(
            "off: the node stops when {user}'s last session ends, and starts again only at their next login; to \
             keep it running, {}",
            fix(user, nixos)
        ))),
        Ok(r) => p.state("unknown").why(Some(format!("no reading: {}", r.tail(200)))),
        Err(e) => p.state("unknown").why(Some(format!("no reading: {e}"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::common::Fake;

    #[test]
    fn its_part_is_ok_when_on_and_failing_with_the_fix_when_off() {
        let on = Fake::new(&[("loginctl show-user 1000 -p Linger --value", 0, "yes\n")]);
        let p = part(&on, 1000, "james", false).unwrap();
        assert_eq!((p.id.as_str(), p.state.as_str()), ("linger", "ok"));
        assert_eq!(on.calls(), ["loginctl show-user 1000 -p Linger --value"]);

        let off = Fake::new(&[("loginctl show-user", 0, "no\n")]);
        let p = part(&off, 1000, "james", false).unwrap();
        assert_eq!(p.state, "failing");
        assert!(p.why.unwrap().ends_with("to keep it running, run sudo loginctl enable-linger james once"));
        let p = part(&off, 1000, "james", true).unwrap();
        assert!(p.why.unwrap().ends_with(
            "set users.users.james.linger = true; in this machine's NixOS configuration, then sudo nixos-rebuild switch"
        ));
    }

    #[test]
    fn no_loginctl_is_no_part_and_one_that_fails_is_unknown() {
        assert_eq!(part(&Fake::new(&[]), 1000, "james", false), None);
        let failing = Fake::new(&[("loginctl show-user", 1, "Failed to get user: No such user\n")]);
        let p = part(&failing, 1000, "james", false).unwrap();
        assert_eq!(
            (p.state.as_str(), p.why.as_deref()),
            ("unknown", Some("no reading: Failed to get user: No such user"))
        );
    }
}
