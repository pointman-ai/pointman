//! The Secure Enclave's key and the Keychain, through swift/DeviceKey.swift (CryptoKit, as the SwiftUI app does).

use std::ffi::{CString, c_char};

use crate::{Problem, Signer};

unsafe extern "C" {
    fn next_device_enclave() -> bool;
    fn next_device_public_key(service: *const c_char, out: *mut u8) -> i32;
    fn next_device_sign(service: *const c_char, data: *const u8, len: usize, out: *mut u8) -> i32;
    fn next_keychain_read(service: *const c_char, account: *const c_char, out: *mut u8, cap: usize, len: *mut isize) -> i32;
    fn next_keychain_write(service: *const c_char, account: *const c_char, data: *const u8, len: usize) -> i32;
    fn next_device_computer_name(out: *mut u8, cap: usize) -> isize;
    fn next_device_owner_check(reason: *const c_char) -> i32;
}

/// The shim's codes: 0 done, 1 no enclave, 2 the enclave refused, 3 too small, else the Keychain's OSStatus.
fn problem(code: i32) -> Result<(), Problem> {
    match code {
        0 => Ok(()),
        1 => Err(Problem::NoEnclave),
        2 => Err(Problem::Enclave),
        other => Err(Problem::Keychain(other)),
    }
}

pub fn available() -> bool {
    unsafe { next_device_enclave() }
}

/// The enclave's key, kept under a Keychain service.
pub struct Enclave {
    service: CString,
}

impl Enclave {
    pub fn new(service: &str) -> Enclave {
        Enclave { service: CString::new(service).expect("a service name has no NUL") }
    }
}

impl Signer for Enclave {
    fn public_key(&self) -> Result<[u8; 65], Problem> {
        let mut out = [0u8; 65];
        problem(unsafe { next_device_public_key(self.service.as_ptr(), out.as_mut_ptr()) })?;
        Ok(out)
    }

    fn sign(&self, data: &[u8]) -> Result<[u8; 64], Problem> {
        let mut out = [0u8; 64];
        problem(unsafe { next_device_sign(self.service.as_ptr(), data.as_ptr(), data.len(), out.as_mut_ptr()) })?;
        Ok(out)
    }
}

/// A generic-password item's data; None when there's none.
pub fn read(service: &str, account: &str) -> Result<Option<Vec<u8>>, Problem> {
    let (s, a) = (CString::new(service).unwrap(), CString::new(account).unwrap());
    let mut buf = vec![0u8; 4096];
    loop {
        let mut len: isize = 0;
        let code = unsafe { next_keychain_read(s.as_ptr(), a.as_ptr(), buf.as_mut_ptr(), buf.len(), &mut len) };
        if code == 3 && len > buf.len() as isize {
            buf.resize(len as usize, 0);
            continue;
        }
        problem(code)?;
        if len < 0 {
            return Ok(None);
        }
        buf.truncate(len as usize);
        return Ok(Some(buf));
    }
}

pub fn write(service: &str, account: &str, data: &[u8]) -> Result<(), Problem> {
    let (s, a) = (CString::new(service).unwrap(), CString::new(account).unwrap());
    problem(unsafe { next_keychain_write(s.as_ptr(), a.as_ptr(), data.as_ptr(), data.len()) })
}

/// System Settings › Sharing's name for this Mac.
pub fn computer_name() -> Option<String> {
    let mut buf = vec![0u8; 256];
    let n = unsafe { next_device_computer_name(buf.as_mut_ptr(), buf.len()) };
    if n < 0 {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf8(buf).ok()
}

/// The device owner's check, blocking until it's answered (swift/DeviceKey.swift's codes: 0 it's you, 4 cancelled,
/// 5 no password set, 6 didn't pass, 7 can't be asked). A reason with a NUL in it can't be shown, so it isn't asked.
pub fn owner_check(reason: &str) -> i32 {
    let Ok(r) = CString::new(reason) else { return 7 };
    unsafe { next_device_owner_check(r.as_ptr()) }
}
