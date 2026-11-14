//! The device owner's check before this Mac signs something that lets another act as you (VEL-105): an approval's
//! Approve, Let in, and taking a device off your list, as the SwiftUI app's OwnerCheck asks (TrustedDevices.swift,
//! Approvals.swift), and a permission card's Approve too (Next asks there as well). LocalAuthentication's
//! device-owner policy: Touch ID, or the login password. Cancelled or failed, nothing is signed and nothing is sent.
//!
//! [`Check`] is what asks: [`system`] in the app, a test's own in tests (it answers at once and keeps what it was
//! asked).

use std::sync::Arc;

/// What asks: Ok when it's you, else why not, in words.
pub type Check = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// The check was cancelled (Swift's words).
pub const CANCELLED: &str = "Cancelled.";
/// No password to check with (Swift's words).
pub const NO_PASSCODE: &str = "Set a passcode on this device first: letting a device in asks for it.";
/// The check was asked and didn't pass.
pub const DIDNT_PASS: &str = "That wasn't confirmed as you, so nothing was signed.";
/// The check can't be asked here (no enclave or LocalAuthentication, or not a Mac).
pub const CANT_CHECK: &str = "This device can't check it's you.";

/// The system's check. It blocks until the person answers, so it runs where the write does, off the main thread.
pub fn system() -> Check {
    Arc::new(ask)
}

/// Asks the system's check, saying `reason` ("let mac-m4 run pm post as you").
pub fn ask(reason: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return words(crate::enclave::owner_check(reason));
    #[cfg(not(target_os = "macos"))]
    {
        let _ = reason;
        Err(CANT_CHECK.into())
    }
}

/// The shim's code in words.
pub fn words(code: i32) -> Result<(), String> {
    match code {
        0 => Ok(()),
        4 => Err(CANCELLED.into()),
        5 => Err(NO_PASSCODE.into()),
        6 => Err(DIDNT_PASS.into()),
        _ => Err(CANT_CHECK.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shim's codes say what happened, in Swift's words where Swift has them.
    #[test]
    fn the_checks_codes_in_words() {
        assert_eq!(words(0), Ok(()));
        assert_eq!(words(4), Err(CANCELLED.into()));
        assert_eq!(words(5), Err(NO_PASSCODE.into()));
        assert_eq!(words(6), Err(DIDNT_PASS.into()));
        assert_eq!(words(7), Err(CANT_CHECK.into()));
        assert_eq!(words(-1), Err(CANT_CHECK.into()));
    }
}
