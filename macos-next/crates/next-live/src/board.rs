//! James's own board as the app (VEL-44): Next opens the settings file's `[board] url`, signed in as James with a
//! pairing link from his current app (sign_in.rs; Next's own Keychain item, never the SwiftUI app's), and writes
//! nothing unless `[board] writes` names a thread, and then only in that thread. Two locks hold it: the board refuses
//! a write before it's asked for (writes.rs and the rest say why on the status line), and the client refuses any call
//! that isn't a named read, on its own (pointman-client's guard), so a write the board forgot never leaves the Mac.

use std::cell::RefCell;
use std::rc::Rc;

pub use pointman_client::Writes;

use crate::{Launch, LiveBoard};

/// Next's own Keychain item for its app token on the board (account: the board's host). Never the SwiftUI app's.
pub const TOKEN_SERVICE: &str = "ai.aurelio.pointman.next.board";

/// What `[board] writes` allows: one thread, or nothing (empty or missing: read-only).
pub fn writes(setting: Option<&str>) -> Writes {
    match setting.map(str::trim) {
        Some(t) if !t.is_empty() => Writes::Thread(t.to_string()),
        _ => Writes::None,
    }
}

/// The status line's words for the board under `writes`: "Read-only: james.pointman.network".
pub fn status(url: &str, writes: &Writes) -> String {
    let host = crate::test_board::host(url).unwrap_or_else(|| url.trim().to_string());
    match writes {
        Writes::None => format!("Read-only: {host}"),
        Writes::Thread(t) => format!("Writes only in {t}: {host}"),
        Writes::All => host,
    }
}

/// The board at `url`, signed in with `token`, under `writes`. No device key is registered while it's read-only
/// (terminals need it, and they're writes).
pub fn open(url: &str, token: &str, writes: &Writes) -> Launch {
    let board = LiveBoard::open(url.trim(), token);
    Launch { board: Rc::new(RefCell::new(board)), status: Some(status(url, writes)), test_board: None, sign_in: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_are_off_unless_a_thread_is_named() {
        assert_eq!(writes(None), Writes::None);
        assert_eq!(writes(Some("  ")), Writes::None);
        assert_eq!(writes(Some(" thr_42 ")), Writes::Thread("thr_42".into()));
        assert_eq!(status("https://james.pointman.network", &Writes::None), "Read-only: james.pointman.network");
        assert_eq!(status("https://james.pointman.network/", &Writes::Thread("thr_42".into())), "Writes only in thr_42: james.pointman.network");
    }
}
