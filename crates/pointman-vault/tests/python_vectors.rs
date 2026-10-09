//! What the Python node's vault (src/messageboard/agent/vault.py, deleted in MB-355) sealed and made,
//! fixed here so secrets it sealed still open: its key file, public key, fingerprint and age recipient,
//! a payload sealed for secret 42 in both formats, and a terminal key sealed for a machine and kind.
//! Made once with that vault before it went (thread 868).
use std::path::PathBuf;

const KEY_FILE: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=\n";
const PUBLIC: &str = "B6N8vBQgk8i3VdwbEOhstCY3StFqqFPtC9/AsrhtHHw=";
const FINGERPRINT: &str = "AAA8-FFF7-03B5-0B22";
const AGE_RECIPIENT: &str = "age1q73he0q5yzfu3d64msd3p6rvksnrwjk3d2598mgtmlqt9wrdr37q2vrn72";
const PAYLOAD: &[u8] = br#"{"kind":"env","vars":{"API_KEY":"python-node-vector"}}"#;
const SEALED_V1: &str = "9f416jz7MjvfjKLBVhPAOLqt11fNhjm4JuEWR9VgZAk6eSE5+Mu+W6Afpn2sqANvd5ajYUXzkThhFeRP3bhdMzMtyLiawLhpOnSpT+\
                         pmnUHPn5Fn9SArtsCNfAcbGdDrxRx6W4xs1Ulo0SLUr2CRTwry";
const SEALED_AGE: &str = "YWdlLWVuY3J5cHRpb24ub3JnL3YxCi0+IFgyNTUxOSB3c0NZRVpwNUU2Y0F3S3FwcnZIL3E1T0ZZWU1OZUZlVXNuNVZZeHZjbG\
                          dzCm9QUEUwVWdDRzlKMUtubTV5U1BEcGtpTUxUb3pZWUZHUXlzWWVOVVM1QXMKLT4gUUktZ3JlYXNlIE1gI2dLIyAyVFdAfU4\
                          gQ2puCitEMkh3NXpuUTFEcEpUckRJWmlZbDJuWFBxTlNIZ2hqUEVweEN2Zzc3MGJ3WjZTTWI5bWE2NUpQVk1jCi0tLSBHSDNJ\
                          ZmVBNktScmJCWDIrNW9YWVlMOFRIWlJYZUJJVm9ROE5PSVBaSDhFCm0Rs+LRTl3u3V2T7Z9CKxUaOjZZc1ebsF0Bvz03SCkBO\
                          tX31RQHGjHAjXyfQIBamwHLm/KFMnuUO7XGVvVEsZsVeksmZi9wytAKCCYpe8oQkVkiQgB6+YjEr3jokUoxdDZ/L/KON8nuMy7r\
                          GfY=";
const SEALED_TERMINAL: &str = "k4QRkAvUhQIyTa40YU26QuoL70dkpF/UJdD1zNuyZ2HlMZuYFkavVcRDUpDqeL8WzPgD0Ur6s1RheoBvZVE6h85tHxurBoxv\
                               GZdUhtjmWbcnHgRWnJmq6cf3YZM=";

/// The Python node's key file in a folder of the test's own (tests run at once).
fn python_key(test: &str) -> (pointman_vault::MachineKey, PathBuf) {
    let dir = std::env::temp_dir().join(format!("pointman-vault-vectors-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("python.key");
    std::fs::write(&path, KEY_FILE).unwrap();
    (pointman_vault::MachineKey::load(&path).unwrap(), dir)
}

#[test]
fn the_python_nodes_key_file_loads_as_the_same_key() {
    let (key, dir) = python_key("key");
    assert_eq!(key.public_key(), PUBLIC);
    assert_eq!(pointman_vault::fingerprint(PUBLIC).unwrap(), FINGERPRINT);
    assert_eq!(pointman_vault::age_recipient(PUBLIC).unwrap(), AGE_RECIPIENT);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_the_python_node_sealed_opens_in_both_formats() {
    let (key, dir) = python_key("seals");
    assert_eq!(pointman_vault::unseal(SEALED_V1, &key, 42).unwrap(), PAYLOAD);
    assert_eq!(pointman_vault::unseal(SEALED_AGE, &key, 42).unwrap(), PAYLOAD);
    // bound to its secret's id, as it was
    assert!(pointman_vault::unseal(SEALED_V1, &key, 43).is_err());
    assert!(pointman_vault::unseal(SEALED_AGE, &key, 43).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_terminal_key_the_python_node_sealed_opens_for_its_machine_and_kind() {
    let (key, dir) = python_key("terminal");
    let opened = pointman_vault::unseal_terminal_key(SEALED_TERMINAL, &key, "mac-m4", "shell").unwrap();
    assert_eq!(&opened[..], (100u8..132).collect::<Vec<u8>>().as_slice());
    assert!(pointman_vault::unseal_terminal_key(SEALED_TERMINAL, &key, "nixos", "shell").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
