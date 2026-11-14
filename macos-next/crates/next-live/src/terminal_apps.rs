//! Settings › Terminals › Open terminals in, on this Mac (VEL-105 step 5b; next_board::terminal_apps): which terminal
//! apps are installed, as macOS knows them by their bundle ids (NSWorkspace's URLForApplicationWithBundleIdentifier, as
//! TerminalApps.swift's `installed`).

use std::time::{Duration, Instant};

use crate::locks::Mutex;
use next_board::TerminalApp;

/// How long one look at what's installed is kept: Settings reads the board on each change, and an app installed
/// meanwhile shows within this.
const KEPT: Duration = Duration::from_secs(10);

static LOOKED: Mutex<Option<(Instant, Vec<TerminalApp>)>> = Mutex::new(None);

/// Pointman's own pane, then each terminal app installed on this Mac, in the Mac's order.
pub fn here() -> Vec<TerminalApp> {
    let mut looked = LOOKED.lock().unwrap();
    if let Some((at, apps)) = looked.as_ref()
        && at.elapsed() < KEPT
    {
        return apps.clone();
    }
    let apps = places(installed);
    *looked = Some((Instant::now(), apps.clone()));
    apps
}

/// Pointman's own pane, then each app whose bundle id `installed` knows, in the Mac's order.
pub fn places(installed: impl Fn(&str) -> bool) -> Vec<TerminalApp> {
    TerminalApp::ALL.into_iter().filter(|a| a.bundle_id().is_none_or(|b| installed(b))).collect()
}

/// Whether macOS has an app with this bundle id, anywhere it looks (not only /Applications).
#[cfg(target_os = "macos")]
fn installed(bundle: &str) -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;
    NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle)).is_some()
}

#[cfg(not(target_os = "macos"))]
fn installed(_bundle: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointmans_own_pane_first_then_what_is_installed_in_the_macs_order() {
        let apps = places(|b| ["net.kovidgoyal.kitty", "com.apple.Terminal", "com.mitchellh.ghostty"].contains(&b));
        assert_eq!(apps, [TerminalApp::Pointman, TerminalApp::Ghostty, TerminalApp::Terminal, TerminalApp::Kitty]);
        assert_eq!(places(|_| false), [TerminalApp::Pointman], "none: the pane only");
    }
}
