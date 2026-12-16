//! The Message Board vault for the Rust node: the same formats and files the Python node had (its
//! `agent/vault.py` went in MB-355; tests/python_vectors.rs keeps what it sealed opening).
//!
//! - **Sealing** is age (age-encryption.org/v1) to the machine's X25519 key, with the secret's id
//!   inside what's sealed and checked on opening. Machines that don't say they open age get the
//!   format before it ("v1": an ephemeral X25519 key agreed with the machine's key, HKDF-SHA256, then
//!   ChaCha20-Poly1305 with the secret's id as associated data). Both open.
//! - **Files:** what's sealed is a small JSON payload, a whole file or some variables from a `.env`
//!   file, and writing one merges variables into a `.env` file without saying any value.
//! - **Secret ids** are 1 and up: 0 and below are refused both ways, so nothing sealed for something
//!   else can pass as a secret.
//! - **A terminal's key** (MB-259) is sealed in a domain of its own ([`seal_terminal_key`]): v1's
//!   layout, but its own HKDF info and the machine and kind as associated data, so no vault job can
//!   open or reseal one (shipwright's review, B1).
//! - **A reveal** (thread 7431 [13784]) is sealed in a domain of its own too ([`seal_reveal`]): to the one-time key
//!   a person's device signed, for one secret and one nonce.
//!
//! No error here ever carries a secret's value.

pub mod jobs;

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use rand_core::{OsRng, RngCore};
use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

/// A secret is at most this big.
pub const MAX_BYTES: u64 = 64 * 1024;
const INFO: &[u8] = b"messageboard secret v1";
const TERMINAL_INFO: &[u8] = b"pointman terminal v1";
const REVEAL_INFO: &[u8] = b"pointman secret reveal v1";
const AGE_HEADER: &[u8] = b"age-encryption.org/v1\n";

/// Why a secret couldn't be read or written. Its message never carries a value.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SecretError(pub String);

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(SecretError(msg.into()))
}

pub type Result<T> = std::result::Result<T, SecretError>;

// ------------------------------------------------------------------ this machine's key

/// This machine's private key: base64 of 32 bytes in an owner-only file, made on first use.
pub struct MachineKey {
    secret: StaticSecret,
}

impl MachineKey {
    pub fn load(path: &Path) -> Result<Self> {
        if path.exists() {
            let text = fs::read_to_string(path).map_err(|e| SecretError(format!("{}: {e}", path.display())))?;
            let raw = B64.decode(text.trim()).map_err(|_| SecretError(format!("{} isn't a key", path.display())))?;
            let bytes: [u8; 32] =
                raw.try_into().map_err(|_| SecretError(format!("{} isn't a 32-byte key", path.display())))?;
            return Ok(Self { secret: StaticSecret::from(bytes) });
        }
        let secret = StaticSecret::random();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| SecretError(format!("{}: {e}", dir.display())))?;
        }
        let mut f = open_new_private(path)?;
        f.write_all(B64.encode(secret.to_bytes()).as_bytes())
            .map_err(|e| SecretError(format!("{}: {e}", path.display())))?;
        Ok(Self { secret })
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self { secret: StaticSecret::from(bytes) }
    }

    /// Its public half, base64, as core stores machine keys.
    pub fn public_key(&self) -> String {
        B64.encode(PublicKey::from(&self.secret).as_bytes())
    }

    fn age_identity(&self) -> Result<age::x25519::Identity> {
        let text = bech32("age-secret-key-", &self.secret.to_bytes()).to_uppercase();
        age::x25519::Identity::from_str(&text).map_err(|_| SecretError("this machine's key isn't an age key".into()))
    }
}

#[cfg(unix)]
fn open_new_private(path: &Path) -> Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| SecretError(format!("{}: {e}", path.display())))
}

#[cfg(not(unix))]
fn open_new_private(path: &Path) -> Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| SecretError(format!("{}: {e}", path.display())))
}

/// A machine's public key, short enough to compare by eye before approving it: 3F2A-91C0-77DE-1B44.
pub fn fingerprint(public: &str) -> Result<String> {
    let raw = B64.decode(public).map_err(|_| SecretError("not an X25519 public key".into()))?;
    if raw.len() != 32 {
        return err("not an X25519 public key");
    }
    let h = hex_upper(&Sha256::digest(&raw)[..8]);
    Ok(h.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-"))
}

fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// The sealed formats this machine opens, for core to choose what to seal to it.
pub fn opens() -> Vec<&'static str> {
    vec!["v1", "age"]
}

fn bech32(hrp: &str, data: &[u8]) -> String {
    let hrp = bech32::Hrp::parse(hrp).expect("a valid prefix");
    bech32::encode::<bech32::Bech32>(hrp, data).expect("short enough")
}

/// A machine's public key (base64) as age writes it: age1…
pub fn age_recipient(public: &str) -> Result<String> {
    let raw = B64.decode(public).map_err(|_| SecretError("not an X25519 public key".into()))?;
    if raw.len() != 32 {
        return err("not an X25519 public key");
    }
    Ok(bech32("age", &raw))
}

fn bound(secret_id: i64) -> Vec<u8> {
    format!("messageboard secret {secret_id}\n").into_bytes()
}

fn v1_cipher(shared: &[u8; 32], ephemeral: &[u8], recipient: &[u8], info: &[u8]) -> ChaCha20Poly1305 {
    let salt = [ephemeral, recipient].concat();
    let mut okm = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(&salt), shared).expand(info, okm.as_mut()).expect("32 bytes is a valid length");
    ChaCha20Poly1305::new(Key::from_slice(okm.as_ref()))
}

fn secret_id_ok(secret_id: i64) -> Result<()> {
    if secret_id <= 0 {
        return err(format!("{secret_id} isn't a secret's id"));
    }
    Ok(())
}

/// A machine's age recipient. Machines' keys are X25519 (age 0.13 deprecates these for new recipients in
/// favour of post-quantum ones); existing machines and their sealed files keep them, so the warning is allowed here.
#[allow(deprecated)]
fn x25519_recipient(recipient: &str) -> Result<age::x25519::Recipient> {
    age::x25519::Recipient::from_str(&age_recipient(recipient)?).map_err(|_| SecretError("not an X25519 public key".into()))
}

fn public_key_of(recipient: &str) -> Result<[u8; 32]> {
    B64.decode(recipient)
        .ok()
        .and_then(|r| r.try_into().ok())
        .ok_or_else(|| SecretError("not an X25519 public key".into()))
}

/// payload, openable only with the private key behind `recipient` (a machine's public key, base64):
/// as age when that machine opens it, otherwise the format before it.
pub fn seal(payload: &[u8], recipient: &str, secret_id: i64, as_age: bool) -> Result<String> {
    secret_id_ok(secret_id)?;
    if as_age {
        let r = x25519_recipient(recipient)?;
        let sealed = age::encrypt(&r, &[bound(secret_id), payload.to_vec()].concat())
            .map_err(|_| SecretError("couldn't seal it".into()))?;
        return Ok(B64.encode(sealed));
    }
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    seal_v1(
        payload,
        &public_key_of(recipient)?,
        INFO,
        secret_id.to_string().as_bytes(),
        StaticSecret::random(),
        nonce,
    )
}

/// v1: an ephemeral X25519 key agreed with the recipient's, HKDF-SHA256 (salt: both public keys) with
/// `info`, then ChaCha20-Poly1305: base64 of ephemeral key ‖ nonce ‖ ciphertext ‖ tag.
fn seal_v1(
    payload: &[u8],
    theirs: &[u8; 32],
    info: &[u8],
    aad: &[u8],
    eph: StaticSecret,
    nonce: [u8; 12],
) -> Result<String> {
    let mine = PublicKey::from(&eph);
    let shared = eph.diffie_hellman(&PublicKey::from(*theirs));
    let sealed = v1_cipher(shared.as_bytes(), mine.as_bytes(), theirs, info)
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: payload, aad })
        .map_err(|_| SecretError("couldn't seal it".into()))?;
    Ok(B64.encode([mine.as_bytes().as_slice(), &nonce, &sealed].concat()))
}

fn open_v1(raw: &[u8], key: &MachineKey, info: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    if raw.len() < 44 + 16 {
        return None;
    }
    let (eph, rest) = raw.split_at(32);
    let (nonce, body) = rest.split_at(12);
    let eph: [u8; 32] = eph.try_into().unwrap();
    let shared = key.secret.diffie_hellman(&PublicKey::from(eph));
    let mine = PublicKey::from(&key.secret);
    v1_cipher(shared.as_bytes(), &eph, mine.as_bytes(), info)
        .decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad })
        .ok()
}

fn terminal_aad(machine: &str, kind: &str) -> Vec<u8> {
    format!("{machine}\n{kind}").into_bytes()
}

/// A terminal's fresh 32-byte key (MB-259), sealed to a machine (`recipient`, its public key in
/// base64) for one kind of terminal there: v1's layout (92 bytes), HKDF info `pointman terminal v1`,
/// associated data `"{machine}\n{kind}"`. The apps seal; the node opens with [`unseal_terminal_key`].
pub fn seal_terminal_key(key: &[u8; 32], recipient: &str, machine: &str, kind: &str) -> Result<String> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let theirs = public_key_of(recipient)?;
    seal_v1(key, &theirs, TERMINAL_INFO, &terminal_aad(machine, kind), StaticSecret::random(), nonce)
}

/// A terminal's key, if it was sealed to this machine's key for this machine's name and this kind.
pub fn unseal_terminal_key(sealed: &str, key: &MachineKey, machine: &str, kind: &str) -> Result<Zeroizing<[u8; 32]>> {
    let cant = || SecretError("this machine's key can't open it, for this machine and kind of terminal".into());
    let raw = B64.decode(sealed.trim()).map_err(|_| cant())?;
    if raw.len() != 32 + 12 + 32 + 16 {
        return Err(cant());
    }
    let opened = Zeroizing::new(open_v1(&raw, key, TERMINAL_INFO, &terminal_aad(machine, kind)).ok_or_else(cant)?);
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&opened);
    Ok(out)
}

fn reveal_aad(name: &str, nonce: &str) -> Vec<u8> {
    format!("{name}\n{nonce}").into_bytes()
}

/// A secret's payload as it's shown to a person once (thread 7431 [13784]): sealed to `to`, the one-time X25519 key
/// (base64) their device made and signed for this reveal, in v1's layout with HKDF info `pointman secret reveal v1`,
/// and the secret's name and the signed nonce as associated data (`"{name}\n{nonce}"`, as signed). Only that device
/// opens it, for that reveal; no vault job does.
pub fn seal_reveal(payload: &[u8], to: &str, name: &str, nonce: &str) -> Result<String> {
    let mut aead_nonce = [0u8; 12];
    OsRng.fill_bytes(&mut aead_nonce);
    let theirs = public_key_of(to)?;
    seal_v1(payload, &theirs, REVEAL_INFO, &reveal_aad(name, nonce), StaticSecret::random(), aead_nonce)
}

/// What [`seal_reveal`] sealed, opened with the device's one-time key, as the apps open it.
pub fn open_reveal(sealed: &str, key: &MachineKey, name: &str, nonce: &str) -> Result<Vec<u8>> {
    let cant = || SecretError("that key can't open it, for this secret and this reveal".into());
    let raw = B64.decode(sealed.trim()).map_err(|_| cant())?;
    open_v1(&raw, key, REVEAL_INFO, &reveal_aad(name, nonce)).ok_or_else(cant)
}

/// What `sealed` holds, if this machine's key can open it and it's the secret `secret_id`.
pub fn unseal(sealed: &str, key: &MachineKey, secret_id: i64) -> Result<Vec<u8>> {
    secret_id_ok(secret_id)?;
    let cant = || SecretError("this Mac's key can't open it (was the key replaced after it was shared?)".into());
    let raw = B64.decode(sealed.trim()).map_err(|_| cant())?;
    if raw.starts_with(AGE_HEADER) {
        let opened = age::decrypt(&key.age_identity()?, &raw).map_err(|_| cant())?;
        let b = bound(secret_id);
        if !opened.starts_with(&b) {
            return err("that sealed copy is for another secret");
        }
        return Ok(opened[b.len()..].to_vec());
    }
    open_v1(&raw, key, INFO, secret_id.to_string().as_bytes()).ok_or_else(cant)
}

/// A sealed conversation's format: v1 held the file as it was, v2 holds it zstd-compressed (thread 7940
/// [9784]: a transcript is a small part of itself compressed). What's sealed now is v2, and only v2 opens.
pub const CONVERSATION_FORMAT: u32 = 2;
/// At most what a sealed conversation opens to, so a small sealed file can't fill the disk.
pub const CONVERSATION_MAX: u64 = 2 << 30;
const CONVERSATION_LEVEL: i32 = 3;

/// What a sealed conversation starts with, before its bytes: its domain, format, agent and conversation, so
/// nothing sealed as something else (a secret, another agent's conversation) opens as this one.
fn conversation_bound(format: u32, handle: &str, session_id: &str) -> Vec<u8> {
    format!("pointman conversation v{format}\n{handle}\n{session_id}\n").into_bytes()
}

/// A Claude Code conversation's file (an agent moved to another machine, MB-418), compressed (zstd) and
/// sealed with age to that machine's key (`recipient`, its public key in base64): the raw age file, bound to
/// the agent and its conversation. The machine opens it with [`unseal_conversation`]; whoever carries it in
/// between can't.
pub fn seal_conversation(payload: &[u8], recipient: &str, handle: &str, session_id: &str) -> Result<Vec<u8>> {
    let r = x25519_recipient(recipient)?;
    let mut plain = conversation_bound(CONVERSATION_FORMAT, handle, session_id);
    zstd::stream::copy_encode(payload, &mut plain, CONVERSATION_LEVEL)
        .map_err(|e| SecretError(format!("couldn't compress it: {e}")))?;
    age::encrypt(&r, &plain).map_err(|_| SecretError("couldn't seal it".into()))
}

/// A conversation's file, if this machine's key opens it, it's this agent's conversation, and it's in this
/// format ([`CONVERSATION_FORMAT`]).
pub fn unseal_conversation(sealed: &[u8], key: &MachineKey, handle: &str, session_id: &str) -> Result<Vec<u8>> {
    let opened = age::decrypt(&key.age_identity()?, sealed)
        .map_err(|_| SecretError("this machine's key can't open it: it was sealed for another".into()))?;
    let b = conversation_bound(CONVERSATION_FORMAT, handle, session_id);
    if !opened.starts_with(&b) {
        if (1..CONVERSATION_FORMAT).any(|v| opened.starts_with(&conversation_bound(v, handle, session_id))) {
            return err(format!("it was sealed by an older node (not format v{CONVERSATION_FORMAT}): update that node"));
        }
        return err("that sealed copy is another agent's, or another conversation");
    }
    let cant = |e: std::io::Error| SecretError(format!("couldn't decompress it: {e}"));
    let decoder = zstd::stream::Decoder::new(&opened[b.len()..]).map_err(cant)?;
    let mut bytes = Vec::new();
    std::io::copy(&mut std::io::Read::take(decoder, CONVERSATION_MAX + 1), &mut bytes).map_err(cant)?;
    if bytes.len() as u64 > CONVERSATION_MAX {
        return err(format!("it opens to more than {} GB", CONVERSATION_MAX >> 30));
    }
    Ok(bytes)
}

// ------------------------------------------------------------------ files

fn env_line() -> Regex {
    Regex::new(r"^(\s*(?:export\s+)?)([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$").unwrap()
}

/// Where a session means: absolute, ~, or relative to its folder. Only under the home folder.
pub fn resolve(path: &str, cwd: Option<&str>, home: &Path) -> Result<PathBuf> {
    let home = canonical(home);
    let path = path.trim();
    let mut p = if path == "~" {
        home.clone()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    };
    if !p.is_absolute() {
        match cwd {
            Some(c) if !c.is_empty() => p = Path::new(c).join(p),
            _ => return err(format!("{path}: give an absolute path (the board doesn't know this session's folder)")),
        }
    }
    let p = canonical(&p);
    if !p.starts_with(&home) {
        return err(format!("{} isn't under {}", p.display(), home.display()));
    }
    Ok(p)
}

/// Like Python's Path.resolve(strict=False): symlinks resolved for the part that exists, `..` and
/// `.` removed from the rest.
fn canonical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
        if let Ok(real) = fs::canonicalize(&out) {
            out = real;
        }
    }
    out
}

/// Places under home a secret is never read from or written to, even when a session asks: keys
/// and the board's own credentials (`.ssh`, `.claude`, `.claude.json`, `.config/pointman`,
/// the machine key's folder: `Library/…` on a Mac, `.local/state/message-board` elsewhere), all of
/// `~/Library`, and the shell's start-up files (a line there runs in every new shell).
pub const PROTECTED: &[&str] = &[
    ".ssh",
    "Library",
    ".config/pointman",
    ".local/state/message-board",
    ".claude",
    ".claude.json",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
];

/// The protected place (as `~/…`) a path is in, if any: compared after symlinks, and without regard
/// to case (a Mac's disk doesn't care whether it's ~/library or ~/Library).
pub fn protected(path: &Path, home: &Path) -> Option<String> {
    let (p, home) = (canonical(path), canonical(home));
    let lower =
        |p: &Path| -> Vec<String> { p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect() };
    let (p, home) = (lower(&p), lower(&home));
    let rel = p.strip_prefix(home.as_slice())?;
    PROTECTED.iter().find_map(|entry| {
        let e: Vec<String> = entry.split('/').map(|c| c.to_lowercase()).collect();
        rel.starts_with(&e).then(|| format!("~/{entry}"))
    })
}

fn not_protected(path: &Path, home: &Path) -> Result<()> {
    match protected(path, home) {
        Some(place) => {
            err(format!("{} is in {place}, which secrets are never read from or written to", path.display()))
        }
        None => Ok(()),
    }
}

/// A whole-file secret's name, as a base name only: never empty, `.` or `..`, and no `/` or `\`.
fn base_name(name: &str) -> Result<String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return err("the secret's file name isn't a plain file name");
    }
    Ok(name.to_string())
}

/// A .env file's variables, as written (quotes kept): the last definition wins, as in a shell.
pub fn env_vars(text: &str) -> Vec<(String, String)> {
    let re = env_line();
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(m) = re.captures(line) {
            let (k, v) = (m[2].to_string(), m[3].to_string());
            if let Some(slot) = out.iter_mut().find(|(name, _)| *name == k) {
                slot.1 = v;
            } else {
                out.push((k, v));
            }
        }
    }
    out
}

/// The payload to seal, and what may be said about it (names and sizes). keys: just those
/// variables from a .env file; otherwise the whole file. Never from a protected place under `home`.
pub fn read(path: &Path, keys: &[String], home: &Path) -> Result<(Vec<u8>, Value)> {
    not_protected(path, home)?;
    if !path.is_file() {
        return err(format!("{} isn't a file", path.display()));
    }
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size > MAX_BYTES {
        return err(format!("{} is {size} bytes; a secret is at most {} KB", path.display(), MAX_BYTES / 1024));
    }
    let data = fs::read(path).map_err(|e| SecretError(format!("{}: {e}", path.display())))?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if keys.is_empty() {
        let payload = json!({"kind": "file", "name": name, "data": B64.encode(&data)});
        return Ok((payload.to_string().into_bytes(), json!({"kind": "file", "name": name, "bytes": data.len()})));
    }
    let text =
        String::from_utf8(data).map_err(|_| SecretError(format!("{name} isn't a text file of KEY=value lines")))?;
    let found = env_vars(&text);
    let get = |k: &str| found.iter().find(|(name, _)| name == k).map(|(_, v)| v.clone());
    let missing: Vec<&str> = keys.iter().filter(|k| get(k).is_none()).map(|k| k.as_str()).collect();
    if !missing.is_empty() {
        let mut has: Vec<&str> = found.iter().map(|(k, _)| k.as_str()).collect();
        has.sort();
        let has = if has.is_empty() { String::new() } else { format!(" (it has {})", has.join(", ")) };
        return err(format!("{name} doesn't set {}{has}", missing.join(", ")));
    }
    let mut vars = Map::new();
    for k in keys {
        let v = get(k).unwrap();
        if v.contains(['\n', '\r']) {
            return err(format!("{k}'s value has a line break in it"));
        }
        let first = v.chars().next();
        if matches!(first, Some('"') | Some('\'')) && (v.len() < 2 || !v.ends_with(first.unwrap())) {
            return err(format!("{k} runs over more than one line: share the whole file instead (no keys)"));
        }
        vars.insert(k.clone(), Value::String(v));
    }
    let payload = json!({"kind": "env", "vars": vars});
    Ok((payload.to_string().into_bytes(), json!({"kind": "env", "name": keys.join(", "), "keys": keys})))
}

fn parse(payload: &[u8]) -> Result<Value> {
    serde_json::from_slice(payload).map_err(|_| SecretError("the secret isn't one this node can read".into()))
}

/// Where write puts it: a folder gets the file's own name, or .env for variables.
pub fn destination(payload: &[u8], target: &Path) -> Result<PathBuf> {
    let p = parse(payload)?;
    if !target.is_dir() {
        return Ok(target.to_path_buf());
    }
    Ok(if p["kind"] == "file" {
        target.join(base_name(p["name"].as_str().unwrap_or("secret"))?)
    } else {
        target.join(".env")
    })
}

/// A variables payload as an environment for one command (`mb vault run`): values without the
/// quotes they were written with in the .env file.
pub fn environment(payload: &[u8]) -> Result<Vec<(String, String)>> {
    let p = parse(payload)?;
    if p["kind"] != "env" {
        return err("that's a whole file, not variables");
    }
    Ok(p["vars"]
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), unquote(v.as_str().unwrap_or("")))).collect())
        .unwrap_or_default())
}

/// A whole-file payload's name and bytes.
pub fn file_bytes(payload: &[u8]) -> Result<(String, Vec<u8>)> {
    let p = parse(payload)?;
    if p["kind"] != "file" {
        return err("that's variables, not a file");
    }
    let data = B64
        .decode(p["data"].as_str().unwrap_or(""))
        .map_err(|_| SecretError("the secret isn't one this node can read".into()))?;
    Ok((base_name(p["name"].as_str().unwrap_or("secret"))?, data))
}

fn unquote(v: &str) -> String {
    let b = v.as_bytes();
    if b.len() >= 2 && b[0] == b[b.len() - 1] && (b[0] == b'"' || b[0] == b'\'') {
        let inner = &v[1..v.len() - 1];
        return if b[0] == b'"' { inner.replace("\\\"", "\"").replace("\\n", "\n") } else { inner.to_string() };
    }
    v.to_string()
}

/// Replace target with data, readable only by its owner, never half-written.
fn write_private(target: &Path, data: &[u8]) -> Result<()> {
    let dir = target.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| SecretError(format!("{}: {e}", dir.display())))?;
    let name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut suffix = [0u8; 6];
    OsRng.fill_bytes(&mut suffix);
    let tmp = dir.join(format!(".{name}.{}", hex_upper(&suffix).to_lowercase()));
    let result = (|| -> std::io::Result<()> {
        #[cfg(unix)]
        let mut f = {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?
        };
        #[cfg(not(unix))]
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        fs::rename(&tmp, target)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return err(format!("{}: {e}", target.display()));
    }
    Ok(())
}

/// True when target is in a git repository that doesn't ignore it (it could be committed).
pub fn tracked_risk(target: &Path) -> bool {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else { return false };
    match Command::new("git")
        .args(["-c", "core.fsmonitor=false"]) // a repository's own config could run a command (review, L3)
        .arg("-C")
        .arg(dir)
        .args(["check-ignore", "-q"])
        .arg(name)
        .output()
    {
        Ok(out) => out.status.code() == Some(1),
        Err(_) => false,
    }
}

/// Write an opened payload: a file as it was, or variables merged into a .env file (added, or
/// replacing ones already set only with overwrite). Says what it did, without values. Never into a
/// protected place under `home`, and never a variable that would add lines.
pub fn write(payload: &[u8], target: &Path, overwrite: bool, home: &Path) -> Result<String> {
    let p = parse(payload)?;
    let target = destination(payload, target)?;
    not_protected(&target, home)?;
    let mut done;
    if p["kind"] == "file" {
        if target.exists() && !overwrite {
            return err(format!("{} already exists (overwrite=True replaces it)", target.display()));
        }
        let (name, data) = file_bytes(payload)?;
        write_private(&target, &data)?;
        done = format!("Saved {name} to {} (owner-only)", target.display());
    } else {
        let new: Vec<(String, String)> = p["vars"]
            .as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string())).collect())
            .unwrap_or_default();
        // a forged payload mustn't add lines (or a name that isn't one) to the file
        let name = Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap();
        for (k, v) in &new {
            if !name.is_match(k) {
                return err("the secret has a variable name that isn't one");
            }
            if v.contains(['\n', '\r']) {
                return err(format!("{k}'s value has a line break in it"));
            }
        }
        let existing = if target.exists() {
            fs::read_to_string(&target).map_err(|e| SecretError(format!("{}: {e}", target.display())))?
        } else {
            String::new()
        };
        let lines: Vec<&str> = existing.lines().collect();
        let new_value = |k: &str| new.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let clash: Vec<String> = env_vars(&existing)
            .into_iter()
            .filter(|(k, v)| new_value(k).is_some_and(|nv| nv != *v))
            .map(|(k, _)| k)
            .collect();
        if !clash.is_empty() && !overwrite {
            let which = if clash.len() == 1 { "it" } else { "them" };
            return err(format!(
                "{} already sets {} (overwrite=True replaces {which})",
                target.display(),
                clash.join(", ")
            ));
        }
        let re = env_line();
        let mut out: Vec<String> = Vec::new();
        let mut set: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for line in lines {
            if let Some(m) = re.captures(line) {
                if let Some(v) = new_value(&m[2]) {
                    if !seen.insert(m[2].to_string()) {
                        continue; // a later definition would win over the new one
                    }
                    set.push(m[2].to_string());
                    out.push(format!("{}{}={v}", &m[1], &m[2]));
                    continue;
                }
            }
            out.push(line.to_string());
        }
        let added: Vec<String> = new.iter().filter(|(k, _)| !seen.contains(k)).map(|(k, _)| k.clone()).collect();
        for k in &added {
            out.push(format!("{k}={}", new_value(k).unwrap()));
        }
        write_private(&target, format!("{}\n", out.join("\n")).as_bytes())?;
        set.sort();
        let mut parts = Vec::new();
        if !added.is_empty() {
            parts.push(format!("added {}", added.join(", ")));
        }
        if !set.is_empty() {
            parts.push(format!("set {}", set.join(", ")));
        }
        done = format!("Saved to {} (owner-only): {}", target.display(), parts.join("; "));
    }
    if tracked_risk(&target) {
        let name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        done += &format!(". ⚠ git doesn't ignore {name} here: add it to .gitignore before committing");
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-live-0123456789abcdef";

    #[test]
    fn sealed_for_one_machine_and_one_secret_in_both_formats() {
        let dir = tempfile::tempdir().unwrap();
        let key = MachineKey::load(&dir.path().join("k")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(dir.path().join("k")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let again = MachineKey::load(&dir.path().join("k")).unwrap();
        assert_eq!(again.public_key(), key.public_key()); // made once
        let other = MachineKey::load(&dir.path().join("other")).unwrap();
        for as_age in [false, true] {
            let sealed = seal(b"payload", &key.public_key(), 7, as_age).unwrap();
            assert!(!String::from_utf8_lossy(&B64.decode(&sealed).unwrap()).contains("payload"));
            assert_eq!(B64.decode(&sealed).unwrap().starts_with(AGE_HEADER), as_age);
            assert_eq!(unseal(&sealed, &key, 7).unwrap(), b"payload");
            assert!(unseal(&sealed, &key, 8).is_err()); // not another secret's seal
            assert!(unseal(&sealed, &other, 7).is_err()); // nor another machine's
        }
    }

    /// A reveal sealed with a fixed ephemeral key and nonce, as Python's `cryptography` seals it (X25519, HKDF-SHA256,
    /// ChaCha20-Poly1305), for the apps' test of opening one (thread 7431 [13784]).
    #[test]
    fn a_reveal_opens_only_on_its_device_for_its_name_and_nonce() {
        let device = MachineKey::from_bytes([3; 32]);
        assert_eq!(device.public_key(), "Xf7dO2vUf2+ijuFdlp1bsOpTd01Ii9r53xxuASSz7yI=");
        let payload = br#"{"kind":"env","vars":{"GRAFANA_API_KEY":"glc_x"}}"#;
        let (name, nonce) = ("GRAFANA_API_KEY", "000102030405060708090a0b0c0d0e0f");
        let to = public_key_of(&device.public_key()).unwrap();
        let fixed =
            seal_v1(payload, &to, REVEAL_INFO, &reveal_aad(name, nonce), StaticSecret::from([1; 32]), [2; 12]).unwrap();
        assert_eq!(
            fixed,
            "pOCSkrZRwni5dyxWn1+puxPZBrRqtoyd+dwrRAn4ogkCAgICAgICAgICAgJqxmVfR2d4nya7kNfgZUCW0NzG+YVBJX4peQtL2jjFaWmwm\
             SZ4CzTjVhynLKNXmBgBcgEhhO6NPs4i/WleE5OI3Q=="
        );
        assert_eq!(open_reveal(&fixed, &device, name, nonce).unwrap(), payload);
        let sealed = seal_reveal(payload, &device.public_key(), name, nonce).unwrap();
        assert_ne!(sealed, fixed, "a fresh ephemeral key and nonce each time");
        assert_eq!(open_reveal(&sealed, &device, name, nonce).unwrap(), payload);
        // not for another secret, another reveal or another key
        assert!(open_reveal(&sealed, &device, "OTHER", nonce).is_err());
        assert!(open_reveal(&sealed, &device, name, "ffffffffffffffffffffffffffffffff").is_err());
        assert!(open_reveal(&sealed, &MachineKey::from_bytes([4; 32]), name, nonce).is_err());
        // and no vault job opens it: its own domain
        assert!(unseal(&sealed, &device, 1).is_err());
        assert!(seal_reveal(payload, "not a key", name, nonce).is_err());
    }

    #[test]
    fn no_secret_is_zero_or_below() {
        let key = MachineKey::from_bytes([3u8; 32]);
        for sid in [0, -1, i64::MIN] {
            for as_age in [false, true] {
                assert!(seal(b"x", &key.public_key(), sid, as_age).unwrap_err().0.contains("isn't a secret's id"));
            }
            let sealed = seal(b"x", &key.public_key(), 1, false).unwrap();
            assert!(unseal(&sealed, &key, sid).unwrap_err().0.contains("isn't a secret's id"));
        }
    }

    /// shipwright's review, B1: a terminal's key and a secret can't pass for each other, so no vault
    /// job (reseal, save) opens a terminal's key, and a key sealed for one machine or kind opens for no other.
    #[test]
    fn a_conversation_opens_only_on_its_machine_for_its_agent() {
        let key = MachineKey::from_bytes([7u8; 32]);
        let text = b"{\"type\":\"user\",\"cwd\":\"/home/j\"}\n".repeat(1000);
        let sealed = seal_conversation(&text, &key.public_key(), "rtx-render", "fe64a1ca").unwrap();
        assert!(sealed.starts_with(AGE_HEADER), "an age file, uploaded as it is");
        assert_eq!(unseal_conversation(&sealed, &key, "rtx-render", "fe64a1ca").unwrap(), text);
        // another machine, agent or conversation: not opened
        assert!(unseal_conversation(&sealed, &MachineKey::from_bytes([8u8; 32]), "rtx-render", "fe64a1ca").is_err());
        assert!(unseal_conversation(&sealed, &key, "scene", "fe64a1ca").is_err());
        assert!(unseal_conversation(&sealed, &key, "rtx-render", "00000000").is_err());
        // and no secret opens as one, nor one as a secret
        let secret = B64.decode(seal(b"x", &key.public_key(), 1, true).unwrap()).unwrap();
        assert!(unseal_conversation(&secret, &key, "rtx-render", "fe64a1ca").is_err());
        assert!(unseal(&B64.encode(&sealed), &key, 1).is_err());
        // compressed: a transcript's repeated lines come to a small part of it
        assert!(sealed.len() < text.len() / 10, "{} sealed of {}", sealed.len(), text.len());
    }

    /// thread 7940 [9784]: a conversation sealed in the old format (v1, uncompressed) says so, rather than
    /// that it's another agent's.
    #[test]
    fn a_conversation_in_the_old_format_says_so() {
        let key = MachineKey::from_bytes([7u8; 32]);
        let r = x25519_recipient(&key.public_key()).unwrap();
        let v1 = age::encrypt(&r, &[conversation_bound(1, "rtx-render", "fe64a1ca"), b"{}\n".to_vec()].concat());
        let e = unseal_conversation(&v1.unwrap(), &key, "rtx-render", "fe64a1ca").unwrap_err();
        assert!(e.0.contains("older node"), "{}", e.0);
        let empty = seal_conversation(b"", &key.public_key(), "a", "b").unwrap();
        assert_eq!(unseal_conversation(&empty, &key, "a", "b").unwrap(), b"");
    }

    #[test]
    fn a_terminals_key_is_its_own_domain() {
        let key = MachineKey::from_bytes([5u8; 32]);
        let t = [9u8; 32];
        let sealed = seal_terminal_key(&t, &key.public_key(), "nixos", "session").unwrap();
        assert_eq!(B64.decode(&sealed).unwrap().len(), 92);
        assert_eq!(*unseal_terminal_key(&sealed, &key, "nixos", "session").unwrap(), t);
        assert!(unseal_terminal_key(&sealed, &key, "nixos", "shell").is_err(), "another kind");
        assert!(unseal_terminal_key(&sealed, &key, "studio", "session").is_err(), "another machine");
        assert!(unseal_terminal_key(&sealed, &MachineKey::from_bytes([6u8; 32]), "nixos", "session").is_err());
        // as a secret, for any id: never
        for sid in [1, 2, 7, 1 << 40] {
            assert!(unseal(&sealed, &key, sid).is_err());
        }
        // and a secret's seal isn't a terminal's key, even with its id spelled as a machine and kind
        let secret = seal(&t, &key.public_key(), 1, false).unwrap();
        assert!(unseal_terminal_key(&secret, &key, "1", "").is_err());
        assert!(unseal_terminal_key(&secret, &key, "nixos", "session").is_err());
    }

    /// The vector for the apps (CryptoKit): every input fixed, so their seal must give these bytes
    /// (checked against Python's cryptography too). Machine key 32 × 0x01, ephemeral key 32 × 0x02,
    /// nonce 12 × 0x03, the terminal's key 32 × 0x09, for a session on nixos.
    #[test]
    fn a_terminals_key_known_answer() {
        let machine = MachineKey::from_bytes([1u8; 32]);
        let sealed = seal_v1(
            &[9u8; 32],
            &public_key_of(&machine.public_key()).unwrap(),
            TERMINAL_INFO,
            &terminal_aad("nixos", "session"),
            StaticSecret::from([2u8; 32]),
            [3u8; 12],
        )
        .unwrap();
        assert_eq!(machine.public_key(), TERMINAL_KAT_MACHINE_PUBLIC);
        assert_eq!(sealed, TERMINAL_KAT_SEALED);
        assert_eq!(*unseal_terminal_key(&sealed, &machine, "nixos", "session").unwrap(), [9u8; 32]);
    }

    const TERMINAL_KAT_MACHINE_PUBLIC: &str = "pOCSkrZRwni5dyxWn1+puxPZBrRqtoyd+dwrRAn4ogk=";
    const TERMINAL_KAT_SEALED: &str =
        "zo060cy2M+x7cMF4FKXHbs0CloUFDTRHRboFhw5YfVkDAwMDAwMDAwMDAwNmPdCnwW2bxM/t23gra9WkdyRO3OwH1FHEg6mtqlHvMoNpP35lyAIK+zuid/mqV8w=";

    #[test]
    fn fingerprints_and_age_spellings() {
        let key = MachineKey::from_bytes([7u8; 32]);
        let fp = fingerprint(&key.public_key()).unwrap();
        assert_eq!(fp.len(), 19);
        assert_eq!(fp.matches('-').count(), 3);
        let recipient = age_recipient(&key.public_key()).unwrap();
        assert!(recipient.starts_with("age1"));
        assert_eq!(key.age_identity().unwrap().to_public().to_string(), recipient);
        assert!(fingerprint("AAAA").is_err());
    }

    #[test]
    fn env_variables_are_read_and_merged_without_saying_values() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join(".env");
        fs::write(&src, format!("# keys\nexport OPENAI_API_KEY={KEY}\nOTHER='x y'\nMULTI=\"a\n")).unwrap();
        let (payload, info) = read(&src, &["OPENAI_API_KEY".to_string()], dir.path()).unwrap();
        assert_eq!(info, json!({"kind": "env", "name": "OPENAI_API_KEY", "keys": ["OPENAI_API_KEY"]}));
        let e = read(&src, &["ANTHROPIC_API_KEY".to_string()], dir.path()).unwrap_err().to_string();
        assert!(e.contains("doesn't set ANTHROPIC_API_KEY") && e.contains("OPENAI_API_KEY") && !e.contains(KEY));
        assert!(read(&src, &["MULTI".to_string()], dir.path()).unwrap_err().to_string().contains("more than one line"));

        let dest = dir.path().join("b").join(".env");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, "A=1\nexport OPENAI_API_KEY=old\nOPENAI_API_KEY=older\n").unwrap();
        let e = write(&payload, &dest, false, dir.path()).unwrap_err().to_string();
        assert!(e.contains("already sets OPENAI_API_KEY") && !e.contains(KEY));
        let done = write(&payload, dest.parent().unwrap(), true, dir.path()).unwrap(); // a folder gets .env
        assert!(!done.contains(KEY) && done.contains("set OPENAI_API_KEY"));
        assert_eq!(fs::read_to_string(&dest).unwrap(), format!("A=1\nexport OPENAI_API_KEY={KEY}\n"));
        assert_eq!(environment(&payload).unwrap(), vec![("OPENAI_API_KEY".to_string(), KEY.to_string())]);
    }

    #[test]
    fn whole_files_round_trip_and_stay_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("creds.json");
        fs::write(&src, b"{\"k\": 1}").unwrap();
        let (payload, info) = read(&src, &[], dir.path()).unwrap();
        assert_eq!(info, json!({"kind": "file", "name": "creds.json", "bytes": 8}));
        let out = dir.path().join("out");
        fs::create_dir_all(&out).unwrap();
        write(&payload, &out, false, dir.path()).unwrap();
        assert_eq!(fs::read(out.join("creds.json")).unwrap(), b"{\"k\": 1}");
        assert!(write(&payload, &out, false, dir.path()).is_err()); // it exists: only with overwrite
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(out.join("creds.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn paths_stay_under_home() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        fs::create_dir_all(h.join("a")).unwrap();
        assert_eq!(resolve("~/a/.env", None, h).unwrap(), canonical(&h.join("a/.env")));
        assert_eq!(resolve(".env", Some(h.join("a").to_str().unwrap()), h).unwrap(), canonical(&h.join("a/.env")));
        assert!(resolve(".env", None, h).is_err()); // relative, with no folder to be relative to
        assert!(resolve("/etc/passwd", None, h).is_err());
        assert!(resolve("~/a/../../x", None, h).is_err());
    }

    /// A forged payload can't name a path, add lines, or reach keys and start-up files.
    #[test]
    fn names_lines_and_protected_places() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let out = h.join("out");
        fs::create_dir_all(&out).unwrap();
        let file =
            |name: &str| json!({"kind": "file", "name": name, "data": B64.encode(b"x")}).to_string().into_bytes();
        // only a base name
        for bad in ["../../.ssh/authorized_keys", "a/b", "a\\b", "", ".", ".."] {
            let e = write(&file(bad), &out, false, h).unwrap_err().to_string();
            assert!(e.contains("isn't a plain file name"), "{bad:?}: {e}");
            assert!(destination(&file(bad), &out).is_err() && file_bytes(&file(bad)).is_err());
        }
        assert!(write(&file("ok.json"), &out, false, h).is_ok());
        assert!(!h.join(".ssh").exists());
        // no line breaks, and only real names, in variables
        let env = |k: &str, v: &str| json!({"kind": "env", "vars": {k: v}}).to_string().into_bytes();
        let e = write(&env("A", "x\nEVIL=1"), &out, false, h).unwrap_err().to_string();
        assert!(e.contains("line break"), "{e}");
        assert!(write(&env("A", "x\ry"), &out, false, h).is_err());
        assert!(write(&env("A=1\nB", "x"), &out, false, h).unwrap_err().to_string().contains("isn't one"));
        assert!(!out.join(".env").exists());
        let src = h.join("cr.env");
        fs::write(&src, "A=x\ry\n").unwrap();
        assert!(read(&src, &["A".to_string()], h).unwrap_err().to_string().contains("line break"));
        // protected places: never read, never written, however they're reached
        for place in [
            ".ssh",
            "Library/Application Support/message-board/agent",
            ".config/pointman/agents",
            ".claude",
            "LIBRARY/Keychains",
        ] {
            fs::create_dir_all(h.join(place)).unwrap();
            fs::write(h.join(place).join("k"), "secret").unwrap();
            let e = read(&h.join(place).join("k"), &[], h).unwrap_err().to_string();
            assert!(e.contains("never read from or written to"), "{place}: {e}");
            assert!(write(&env("A", "1"), &h.join(place), false, h).is_err(), "{place}");
            assert!(!h.join(place).join(".env").exists());
        }
        for f in [".claude.json", ".zshrc", ".zshenv", ".zprofile", ".bashrc", ".bash_profile", ".profile"] {
            assert!(protected(&h.join(f), h).is_some(), "{f}");
            assert!(write(&env("A", "1"), &h.join(f), true, h).is_err(), "{f}");
            assert!(!h.join(f).exists());
        }
        // a link to a protected place is the protected place
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(h.join(".ssh"), h.join("innocent")).unwrap();
            assert_eq!(protected(&h.join("innocent/authorized_keys"), h).as_deref(), Some("~/.ssh"));
            assert!(write(&file("authorized_keys"), &h.join("innocent"), true, h).is_err());
            assert!(!h.join(".ssh/authorized_keys").exists());
        }
        // and what's near them isn't
        assert_eq!(protected(&h.join(".sshkeys"), h), None);
        assert_eq!(protected(&h.join("projects/.ssh-notes"), h), None);
        assert_eq!(protected(&h.join(".config/other"), h), None);
    }
}
