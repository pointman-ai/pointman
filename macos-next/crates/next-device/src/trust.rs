//! The machine keys the person confirmed on this device (terminals-signing.md §6; MachineTrust in the SwiftUI app's
//! Support/TerminalSigning.swift): a terminal's key is sealed only to a machine key whose fingerprint is one of these,
//! whatever core says the machine's key is, so a core handing out a key of its own can't sit in the middle. Kept in
//! the Keychain, this app's only (agents running as the person can write its files): `{machine: [fingerprints]}` as
//! JSON, read once a launch.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::Problem;

/// The app's service (`ai.aurelio.pointman.trusted-machines`), this app's own as [`crate::SERVICE`] is.
pub const SERVICE: &str = "ai.aurelio.pointman.trusted-machines.next";
pub const ACCOUNT: &str = "v1";

/// Where the list is kept.
pub trait Store: Send + Sync {
    fn read(&self) -> Result<Option<Vec<u8>>, Problem>;
    fn write(&self, data: &[u8]) -> Result<(), Problem>;
}

/// In memory: tests, and a system with no Keychain.
#[derive(Default)]
pub struct Memory(Mutex<Option<Vec<u8>>>);

impl Store for Memory {
    fn read(&self) -> Result<Option<Vec<u8>>, Problem> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn write(&self, data: &[u8]) -> Result<(), Problem> {
        *self.0.lock().unwrap() = Some(data.to_vec());
        Ok(())
    }
}

/// The Keychain item under a service.
#[cfg(target_os = "macos")]
struct Keychain(String);

#[cfg(target_os = "macos")]
impl Store for Keychain {
    fn read(&self) -> Result<Option<Vec<u8>>, Problem> {
        crate::enclave::read(&self.0, ACCOUNT)
    }

    fn write(&self, data: &[u8]) -> Result<(), Problem> {
        crate::enclave::write(&self.0, ACCOUNT, data)
    }
}

type All = BTreeMap<String, BTreeSet<String>>;

pub struct MachineTrust {
    store: Box<dyn Store>,
    kept: Mutex<Option<All>>,
    /// the Keychain service it's kept under; None: kept elsewhere (in memory, a test's store)
    service: Option<String>,
}

impl MachineTrust {
    /// This Mac's list, in the Keychain (in memory where there's none).
    pub fn keychain() -> MachineTrust {
        MachineTrust::keychain_in(SERVICE)
    }

    /// A list of its own under another Keychain service (a test board's), never the app's ([`SERVICE`]). Nothing is
    /// read until it's asked.
    pub fn keychain_in(service: &str) -> MachineTrust {
        #[cfg(target_os = "macos")]
        let store: Box<dyn Store> = Box::new(Keychain(service.to_string()));
        #[cfg(not(target_os = "macos"))]
        let store: Box<dyn Store> = Box::<Memory>::default();
        MachineTrust { service: Some(service.to_string()), ..MachineTrust::with_store(store) }
    }

    pub fn in_memory() -> MachineTrust {
        MachineTrust::with_store(Box::<Memory>::default())
    }

    pub fn with_store(store: Box<dyn Store>) -> MachineTrust {
        MachineTrust { store, kept: Mutex::new(None), service: None }
    }

    /// The Keychain service it's kept under; None when it isn't in the Keychain.
    pub fn service(&self) -> Option<&str> {
        self.service.as_deref()
    }

    /// Everything, read from the store once; what can't be read is nothing confirmed.
    fn all(&self) -> All {
        let mut kept = self.kept.lock().unwrap();
        if kept.is_none() {
            let found = self.store.read().ok().flatten().and_then(|d| serde_json::from_slice::<All>(&d).ok()).unwrap_or_default();
            *kept = Some(found);
        }
        kept.clone().unwrap_or_default()
    }

    pub fn trusted(&self, machine: &str) -> BTreeSet<String> {
        self.all().get(machine).cloned().unwrap_or_default()
    }

    /// Confirmed under any of the machine's names: its id, or its hostname (approvals from before TYPES-20 kept the
    /// name, and either is the person's word for that key).
    pub fn is_trusted(&self, fingerprint: &str, machine: &[&str]) -> bool {
        let fp = plain(fingerprint);
        machine.iter().any(|m| self.trusted(m).contains(&fp))
    }

    /// The person compared `fingerprint` with what `machine` shows, and said it matches.
    pub fn trust(&self, fingerprint: &str, machine: &str) -> Result<(), Problem> {
        let mut all = self.all();
        all.entry(machine.to_string()).or_default().insert(plain(fingerprint));
        let data = serde_json::to_vec(&all).expect("a map of strings");
        *self.kept.lock().unwrap() = Some(all);
        self.store.write(&data)
    }
}

/// "9F91-BD99-0A58-A985" for a machine's X25519 key in base64 (vault.py's `fingerprint`); None when it isn't one.
pub fn fingerprint_of_key(key: &str) -> Option<String> {
    let raw = B64.decode(key.trim()).ok()?;
    (raw.len() == 32).then(|| crate::fingerprint(&raw))
}

/// Two fingerprints alike, written however (as core compares them).
pub fn same(a: &str, b: &str) -> bool {
    plain(a) == plain(b)
}

/// Letters and digits, upper case, in fours.
pub fn plain(fp: &str) -> String {
    let chars: Vec<char> = fp.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    chars.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// a store a test can look into after
    struct Shared(Arc<Memory>);

    impl Store for Shared {
        fn read(&self) -> Result<Option<Vec<u8>>, Problem> {
            self.0.read()
        }
        fn write(&self, data: &[u8]) -> Result<(), Problem> {
            self.0.write(data)
        }
    }

    #[test]
    fn a_machine_key_is_confirmed_once_and_known_by_its_id_or_name() {
        let mem = Arc::new(Memory::default());
        let trust = MachineTrust::with_store(Box::new(Shared(mem.clone())));
        assert!(!trust.is_trusted("9F91-BD99-0A58-A985", &["machine_4", "mac-m4"]));
        trust.trust("9f91bd990a58a985", "machine_4").unwrap();
        assert!(trust.is_trusted("9F91-BD99-0A58-A985", &["machine_4", "mac-m4"]), "written however");
        assert!(!trust.is_trusted("9F91-BD99-0A58-A986", &["machine_4"]), "another key isn't");
        assert!(!trust.is_trusted("9F91-BD99-0A58-A985", &["machine_5"]), "nor another machine");
        // kept as the app keeps it, and read back by the next launch
        let kept: serde_json::Value = serde_json::from_slice(&mem.read().unwrap().unwrap()).unwrap();
        assert_eq!(kept, serde_json::json!({"machine_4": ["9F91-BD99-0A58-A985"]}));
        let next = MachineTrust::with_store(Box::new(Shared(mem)));
        assert!(next.is_trusted("9F91-BD99-0A58-A985", &["mac-m4", "machine_4"]));
    }

    #[test]
    fn the_apps_list_is_its_own_item_and_another_is_another() {
        // made without reading: the Keychain is asked the first time a key is looked up
        assert_eq!(SERVICE, "ai.aurelio.pointman.trusted-machines.next", "the app's item, as it was");
        assert_eq!(MachineTrust::keychain().service(), Some(SERVICE));
        assert_eq!(MachineTrust::keychain_in("ai.aurelio.pointman.trusted-machines.next.test").service(), Some("ai.aurelio.pointman.trusted-machines.next.test"));
        assert_eq!(MachineTrust::in_memory().service(), None);
    }

    #[test]
    fn a_machine_keys_fingerprint_is_the_vaults() {
        // vault.py's and pointman-vault's rule: SHA-256 over the key's 32 bytes, its first 16 hex, uppercase, in fours
        let key = B64.encode([9u8; 32]);
        assert_eq!(fingerprint_of_key(&key).unwrap(), "8C0C-C17A-0494-2CC4", "Python's hashlib, worked by hand");
        assert_eq!(fingerprint_of_key(&B64.encode([9u8; 31])), None, "not an X25519 key");
        assert_eq!(fingerprint_of_key("not base64!"), None);
        assert!(same("9f91-bd99-0a58-a985", "9F91BD990A58A985"));
    }
}
