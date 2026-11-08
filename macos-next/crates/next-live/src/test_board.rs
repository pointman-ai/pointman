//! A test board (VEL-44): the board Next is pointed at to be checked against a real core, never James's real one.
//!
//! What it keeps is its own: its device key, the machines it trusts and its token sit in Keychain items of their own
//! ([`DEVICE_SERVICE`], [`TRUST_SERVICE`], [`TOKEN_SERVICE`]), never the app's (`…device-key.next`) or the SwiftUI app's,
//! and its "device registered" mark sits beside the app's, under its own name. [`allowed`] refuses James's real board
//! (and anything not https, but a stand-in on this Mac), so nothing on a test board's path can write to it.

/// James's real board: never a test board, whatever the setting says.
pub const REAL_BOARDS: &[&str] = &["james.pointman.network"];

/// The test board's own Keychain items: its device key, the machines it trusts, its token (account: the board's
/// address).
pub const DEVICE_SERVICE: &str = "ai.aurelio.pointman.device-key.next.test";
pub const TRUST_SERVICE: &str = "ai.aurelio.pointman.trusted-machines.next.test";
pub const TOKEN_SERVICE: &str = "ai.aurelio.pointman.next.test-board";

/// A board address's host, lowercased, without its port: "https://James.Pointman.Network:443/x" gives
/// "james.pointman.network". None: not an http(s) address.
pub fn host(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if authority.starts_with('[') {
        authority.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default().to_string()
    };
    let host = host.trim_end_matches('.').to_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Whether Next may open `url` as a test board. Never James's real board (nor a name under it); https, or http to
/// this Mac only (a stand-in core). Err: why not, in words to show.
pub fn allowed(url: &str) -> Result<(), String> {
    let Some(h) = host(url) else { return Err(format!("{url} isn't a board's address (https://…)")) };
    if REAL_BOARDS.iter().any(|r| h == *r || h.ends_with(&format!(".{r}"))) {
        return Err(format!("{h} is James's real board: a test board can never be it"));
    }
    let local = matches!(h.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    if url.trim().starts_with("http://") && !local {
        return Err(format!("{h} needs https: only a stand-in on this Mac may be http"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_james_real_board() {
        for real in [
            "https://james.pointman.network",
            "https://James.Pointman.Network/",
            "https://james.pointman.network:443/v1/me",
            "https://james.pointman.network./",
            "https://x@james.pointman.network",
            "https://api.james.pointman.network",
        ] {
            assert!(allowed(real).unwrap_err().contains("James's real board"), "{real}");
        }
        assert!(allowed("https://test.pointman.network").is_ok());
        assert!(allowed("https://james-test.pointman.network").is_ok(), "another name, not under it");
        assert!(allowed("http://127.0.0.1:7777").is_ok(), "a stand-in on this Mac");
        assert!(allowed("http://test.pointman.network").unwrap_err().contains("https"));
        assert!(allowed("james.pointman.network").is_err(), "not an address");
        assert!(allowed("").is_err());
    }

    #[test]
    fn its_keychain_items_are_its_own() {
        for s in [DEVICE_SERVICE, TRUST_SERVICE, TOKEN_SERVICE] {
            assert!(s.ends_with(".test") || s.ends_with(".test-board"), "{s}");
            assert_ne!(s, next_device::SERVICE);
            assert_ne!(s, next_device::trust::SERVICE);
        }
    }
}
