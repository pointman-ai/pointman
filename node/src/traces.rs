//! Traces (MB-669; James, thread 23172 [23222]): every run's events go to core as it works, read from its log the way
//! the node reads its steps (runs.rs), so core has every machine's runs, searchable and live (traces.proto's RunEvent,
//! TraceService). Trace was an extension that read one machine's logs; this is its node half.
//!
//! - **Events:** each line of a Claude Code run's stream-json is mapped to RunEvents ([`Mapper`]), numbered from 0 per
//!   run: its prompts (the `-p` command line has `--replay-user-messages`, so each is in the log where the session read
//!   it), what it wrote and thought, each tool call and its result, each turn's end with its tokens and cost, and the
//!   harness's own notes. A run's parts (one that moved accounts or restarted: `run-N-1.json`, `run-N-restarted.json`,
//!   then `run-N.json`) are one run, oldest first, so its events are a function of its files alone.
//! - **Masked first** ([`Masker`]): the secrets the run was given (the run's env by name, `pointman secrets run`'s
//!   values, as salted hashes in `run-N.masks`, never the values), and known key shapes. Each becomes «secret».
//! - **Sent** in batches (100 events, or once the first has waited 2 s: VEL-9) with AppendRunEvents. Core keeps the
//!   first of a seq sent twice, so a node started later sends the run's first event again, hears core's last, and
//!   goes on from there.
//! - **What the run is doing** (its activity and steps, read from the same lines as runs.rs reads them, masked) goes
//!   with the batch once it changed (VEL-9): a running run's later steps reach core this way, not in a PATCH each.
//! - **Extensions told** (`agent.run`, EXT-198): the same activity and steps go to the extensions that may see the
//!   node's agents ([`Tell`]), as the run starts, at most once every 15 s as they change, and once as it ends.
//! - **At its end** the run's whole log, masked and gzipped, goes to the workspace (CreateUpload) and is attached
//!   (AttachRunLog). `run-N.trace` marks a trace that isn't finished in core; a node started later finishes it.
//! - **Backfill** (`pointman traces backfill`): the logs already on disk, oldest first, paced, the same way.
//!
//! Codex's and Gemini's logs are their own formats: they aren't traced (their specs say so, [`HarnessSpec::traced`]),
//! and backfill skips a log with no Claude Code lines in it.
//!
//! [`HarnessSpec::traced`]: crate::harnessspec::HarnessSpec::traced

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use buffa_types::google::protobuf::Timestamp;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tracing::{debug, info, warn};

use crate::harnessspec::HarnessSpec;
use crate::compat::fs::MetadataExt;
use crate::extensions::wire;
use crate::files::Files;
use crate::runs::Seen;
use crate::types::pointman::v1 as pb;
use pb::run_event::Kind;

/// What a secret becomes.
pub const SECRET: &str = "«secret»";
/// An event's words at most (RunEvent.text's limit): the log keeps the rest.
const MAX_TEXT: usize = 16384;
/// A batch: this many events at most, and this many bytes of them (the stream's frames are 1 MiB at most, and a
/// frame escapes the body's quotes again).
const BATCH: usize = 100;
const BATCH_BYTES: usize = 256 << 10;
/// How long new events wait for more before they go: a tool's call and its result, and what's said around them, go in
/// one call, not one each (VEL-9: 1 s since the last send let a lone event go alone, ~2 calls a tool call).
const SEND_EVERY: Duration = Duration::from_secs(2);
/// A run's activity at most (core's, as `PATCH …/runs/{id}` takes it).
const ACTIVITY_MAX: usize = 300;
/// Extensions hear a run's activity change at most this often (`agent.run`).
const TELL_EVERY: Duration = Duration::from_secs(15);
/// How often a run's log is read.
const TICK: Duration = Duration::from_millis(250);
/// Waits before trying again: doubling from the first, at most the last.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(60);
/// Tries in a row without progress (core's last not moving, no answer at all) before a run's trace is left for the
/// next pass: a node started later (finish_left), or backfill's next run. Never a loop on core (shipwright, [23580]).
const STALLS: u32 = 10;
/// A log's attach, tried again however long it takes (the object store refused writes for an hour, MB-662).
const ATTACH_MOST: Duration = Duration::from_secs(300);
/// A value shorter than this is never taken for a secret by its name alone: `"token_count": 5` stays.
const SHORTEST_NAMED: usize = 4;
/// A secret given to a run (its env, `pointman secrets run`) is masked from this long.
const SHORTEST_GIVEN: usize = 8;

// ---------------------------------------------------------------------------------------------------------- masking

/// One secret, as `run-N.masks` keeps it: its length, its first few bytes, and its salted sha256, never the value.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hashed {
    n: usize,
    head: String,
    salt: String,
    sha256: String,
}

impl Hashed {
    pub fn of(value: &str) -> Hashed {
        let mut salt = [0u8; 16];
        rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut salt);
        let salt = hex(&salt);
        let head = value.char_indices().take_while(|(i, _)| *i < 3).map(|(_, c)| c).collect();
        Hashed { n: value.len(), head, sha256: salted(&salt, value), salt }
    }

    fn matches(&self, candidate: &str) -> bool {
        salted(&self.salt, candidate) == self.sha256
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn salted(salt: &str, value: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(value.as_bytes());
    hex(&h.finalize())
}

/// Whether a variable's or a field's name says its value is a secret: a word of it is token, secret, password (pass,
/// passwd, pwd), credential(s), authorization or cookie, or key with another word before it (`api_key`, `apiKey`,
/// `AWS_SECRET_ACCESS_KEY`). A bare `key` (keys.toml's `key = "⌘K"`) isn't, nor are `tokens` (`max_tokens`), nor
/// `passed`.
pub fn secret_name(name: &str) -> bool {
    let mut words: Vec<String> = vec![];
    let mut word = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            words.push(std::mem::take(&mut word));
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            words.push(std::mem::take(&mut word));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        word.push(c.to_ascii_lowercase());
    }
    words.push(word);
    words.retain(|w| !w.is_empty());
    let named = |w: &str| {
        matches!(
            w,
            "token"
                | "secret"
                | "password"
                | "passwd"
                | "pass"
                | "pwd"
                | "credential"
                | "credentials"
                | "authorization"
                | "cookie"
                | "apikey"
                | "privatekey"
                | "accesskey"
                | "secretkey"
        )
    };
    words.iter().any(|w| named(w)) || (words.len() > 1 && words.last().is_some_and(|w| w == "key"))
}

/// A field in a run's text whose value is hidden: a secret's name, or key after another word anywhere in it
/// (`apiKeyValue`, `SECRET_KEY_2`), as pointman-trace's clean() hid them (MB-1007). Only for what the run wrote: an
/// env's names stay secret_name's, so `SSH_KEY_PATH`'s path isn't hidden wherever it's written.
fn secret_field(name: &str) -> bool {
    secret_name(name) || {
        let mut words = name.split(|c: char| !c.is_ascii_alphanumeric()).flat_map(camel).skip(1);
        words.any(|w| w.eq_ignore_ascii_case("key"))
    }
}

/// A name's camelCase words: `apiKeyValue` → api, Key, Value.
fn camel(part: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let b = part.as_bytes();
    for i in 1..b.len() {
        if b[i].is_ascii_uppercase() && (b[i - 1].is_ascii_lowercase() || b[i - 1].is_ascii_digit()) {
            out.push(&part[start..i]);
            start = i;
        }
    }
    if start < part.len() {
        out.push(&part[start..]);
    }
    out
}

/// What hides secrets in a run's words before they leave the node: the secrets it was given, by their hashes, then
/// known key shapes (patchbay's list from pointman-trace's clean(), thread 23172 [23256], and boardsmith's [23264]).
#[derive(Clone, Default)]
pub struct Masker {
    given: Vec<Hashed>,
}

struct Shapes {
    pem: Regex,
    scheme: Regex,
    userinfo: Regex,
    named: Regex,
    pair: Regex,
    jwt: Regex,
    aws: Regex,
    keys: Regex,
    opaque: Regex,
    long: Regex,
    ansi: Regex,
}

fn shapes() -> &'static Shapes {
    static SHAPES: OnceLock<Shapes> = OnceLock::new();
    SHAPES.get_or_init(|| Shapes {
        pem: Regex::new(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)")
            .unwrap(),
        scheme: Regex::new(r#"(?i)(authorization["']?\s*[:=]\s*["']?)?\b(bearer|basic)(\s+)([A-Za-z0-9._~+/=-]{8,})"#)
            .unwrap(),
        userinfo: Regex::new(r"(?i)(\b[a-z][a-z0-9+.-]*://)([^/\s@\x22']+)@").unwrap(),
        // NAME=value, "name": "value", name: value: the name is checked by secret_name, the value is what's hidden
        named: Regex::new(r#"([A-Za-z_][A-Za-z0-9_.-]*)(["']?\s*[:=]\s*["']?)([^\s,"'}\]\)&;]+)"#).unwrap(),
        // ["NAME", "value"], as an env's pairs are written
        pair: Regex::new(r#""([A-Za-z_][A-Za-z0-9_-]*)"(\s*,\s*")([^"]+)""#).unwrap(),
        jwt: Regex::new(r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*").unwrap(),
        aws: Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").unwrap(),
        keys: Regex::new(concat!(
            r"\b(?:sk-ant-[A-Za-z0-9_-]{10,}|sk-[A-Za-z0-9_-]{12,}|[rsp]k_(?:live|test)_[A-Za-z0-9]{8,}",
            r"|whsec_[A-Za-z0-9]{8,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}",
            r"|xox[abposr]-[A-Za-z0-9-]{10,}|glsa_[A-Za-z0-9_]{16,}|glc_[A-Za-z0-9_+/=-]{16,}|ss_[A-Za-z0-9_-]{16,}",
            // Linear, Hugging Face, npm, ElevenLabs (48 lower-case hex), Google, GitLab (shipwright, [23556])
            r"|lin_api_[A-Za-z0-9]{32,}|hf_[A-Za-z0-9]{30,}|npm_[A-Za-z0-9]{36,}|sk_[a-f0-9]{40,}",
            r"|AIza[0-9A-Za-z_-]{35}|glpat-[A-Za-z0-9_-]{20,})"
        ))
        .unwrap(),
        // an opaque key: 32+ letters and digits mixing upper case, lower case and digits (git SHAs and UUIDs are
        // lower-case hex, so they stay searchable: boardsmith, [23264]), after anything but a letter or digit, so
        // `_` is a boundary too: `MY_KEY_Xq7R…` (boardsmith, [23557])
        opaque: Regex::new(r"(?:^|[^A-Za-z0-9])([A-Za-z0-9]{32,})").unwrap(),
        // a long token with dashes or underscores, or in one case: 40+ of them with 6+ digits, as pointman-trace's
        // clean() hid them (MB-1007). Words and lower-case hex stay, so a path, a snake_case name and `blob_<sha256>`
        // are kept.
        long: Regex::new(r"\b[A-Za-z0-9+_-]{40,}={0,2}").unwrap(),
        ansi: Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap(),
    })
}

fn mixed(token: &str) -> bool {
    let has = |f: fn(&u8) -> bool| token.as_bytes().iter().any(f);
    has(u8::is_ascii_uppercase) && has(u8::is_ascii_lowercase) && has(u8::is_ascii_digit)
}

/// A token after bearer or basic that's a credential, not a word: a digit, a capital after its first letter, or one
/// of `._~+/=`.
fn credential_like(token: &str) -> bool {
    token.bytes().any(|b| b.is_ascii_digit() || b".~+/=".contains(&b))
        || token.bytes().skip(1).any(|b| b.is_ascii_uppercase())
}

/// A value hidden because of its name: not one that's short, all digits, a word like true, or hidden already.
fn worth_hiding(value: &str) -> bool {
    value.chars().count() >= SHORTEST_NAMED
        && !value.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && !matches!(value.to_ascii_lowercase().as_str(), "true" | "false" | "null" | "none" | "undefined")
        && !value.contains(SECRET)
        && !matches!(value.to_ascii_lowercase().as_str(), "bearer" | "basic")
}

/// The secrets in an env: each value whose variable's name says it's one, once.
pub fn given_values<'a>(vars: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    vars.into_iter()
        .filter(|(k, v)| secret_name(k) && v.len() >= SHORTEST_GIVEN && seen.insert(*v))
        .map(|(_, v)| v)
        .collect()
}

impl Masker {
    /// The secrets in a run's env, as hashes.
    pub fn of_env<'a>(vars: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Hashed> {
        given_values(vars).into_iter().map(Hashed::of).collect()
    }

    pub fn add(&mut self, given: impl IntoIterator<Item = Hashed>) {
        for h in given {
            if !self.given.contains(&h) {
                self.given.push(h);
            }
        }
    }

    /// The text with every secret in it hidden.
    pub fn mask(&self, text: &str) -> String {
        let mut out = self.given_out(text);
        let s = shapes();
        if out.contains("PRIVATE KEY-----") {
            out = s.pem.replace_all(&out, SECRET).into_owned();
        }
        out = s.keys.replace_all(&out, SECRET).into_owned();
        out = s.jwt.replace_all(&out, SECRET).into_owned();
        out = s.aws.replace_all(&out, SECRET).into_owned();
        // a credential after bearer or basic: in an Authorization header, or one that looks like one, so "a basic
        // implementation" stays (boardsmith, [23373])
        out = s
            .scheme
            .replace_all(&out, |c: &regex::Captures| match c.get(1).is_some() || credential_like(&c[4]) {
                true => format!("{}{}{}{SECRET}", c.get(1).map_or("", |m| m.as_str()), &c[2], &c[3]),
                false => c[0].to_string(),
            })
            .into_owned();
        // a URL's user and password: one with a password, or a long token; `ssh://git@host` keeps its `git`
        out = s
            .userinfo
            .replace_all(&out, |c: &regex::Captures| match c[2].contains(':') || c[2].chars().count() >= 20 {
                true => format!("{}{SECRET}@", &c[1]),
                false => c[0].to_string(),
            })
            .into_owned();
        out = s
            .pair
            .replace_all(&out, |c: &regex::Captures| match secret_field(&c[1]) && worth_hiding(&c[3]) {
                true => format!("\"{}\"{}{SECRET}\"", &c[1], &c[2]),
                false => c[0].to_string(),
            })
            .into_owned();
        out = s
            .named
            .replace_all(&out, |c: &regex::Captures| match secret_field(&c[1]) && worth_hiding(&c[3]) {
                true => format!("{}{}{SECRET}", &c[1], &c[2]),
                false => c[0].to_string(),
            })
            .into_owned();
        out = s
            .opaque
            .replace_all(&out, |c: &regex::Captures| match mixed(&c[1]) {
                // what's before it stays
                true => format!("{}{SECRET}", &c[0][..c[0].len() - c[1].len()]),
                false => c[0].to_string(),
            })
            .into_owned();
        s.long
            .replace_all(&out, |c: &regex::Captures| {
                let t = &c[0];
                let readable = t.split(['_', '-', '+', '=']).all(|part| {
                    !part.bytes().any(|b| b.is_ascii_digit())
                        || part.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                });
                match !readable && t.bytes().filter(u8::is_ascii_digit).count() >= 6 {
                    true => SECRET.to_string(),
                    false => t.to_string(),
                }
            })
            .into_owned()
    }

    /// What can be shown of a text still being written ([`crate::drafts`]): hidden as [`Masker::mask`] does, less any
    /// ending that may turn out to be part of a secret. That's its last word; from where a secret it was given may have
    /// begun (one can have spaces); from a private key's BEGIN with no END; and from a quoted value whose name says
    /// it's one. What it gives for more of the same text always starts with what it gave before.
    pub fn mask_unfinished(&self, text: &str) -> String {
        static BEGUN: OnceLock<(Regex, Regex)> = OnceLock::new();
        let (pem, pair) = BEGUN.get_or_init(|| {
            (
                Regex::new(r"-----BEGIN (?:[A-Z0-9 ]*-{0,5}$|[A-Z0-9 ]*PRIVATE KEY-----)").unwrap(),
                Regex::new(r#""([A-Za-z_][A-Za-z0-9_-]*)"\s*,\s*"([^"]*)$"#).unwrap(),
            )
        });
        let mut end = text.char_indices().rfind(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
        loop {
            let t = &text[..end];
            let mut to = end;
            for h in self.given.iter().filter(|h| !h.head.is_empty()) {
                // only where it would go on past the end
                let from = (0..=t.len().saturating_sub(h.n - 1)).rev().find(|i| t.is_char_boundary(*i)).unwrap_or(0);
                let begun = |i: &usize| {
                    let rest = &t[*i..];
                    rest.len() < h.n && (rest.starts_with(&h.head) || h.head.starts_with(rest))
                };
                to = t[from..].char_indices().map(|(i, _)| from + i).find(begun).map_or(to, |i| to.min(i));
            }
            for m in pem.find_iter(t) {
                let after = &t[m.start()..];
                if !after.contains("-----END ") || !shapes().pem.find(after).is_some_and(|k| k.as_str().contains("-----END ")) {
                    to = to.min(m.start());
                }
            }
            if let Some(c) = pair.captures(t).filter(|c| secret_field(&c[1])) {
                to = to.min(c.get(2).unwrap().start());
            }
            if to == end {
                return self.mask(t);
            }
            end = to; // the cut may now be inside another
        }
    }

    /// The secrets it was given, found by their hashes at each place their first bytes are.
    fn given_out(&self, text: &str) -> String {
        let mut hidden: Vec<(usize, usize)> = vec![];
        for h in &self.given {
            if h.head.is_empty() || h.n > text.len() {
                continue;
            }
            for (i, _) in text.match_indices(h.head.as_str()) {
                let end = i + h.n;
                if end <= text.len() && text.is_char_boundary(end) && h.matches(&text[i..end]) {
                    hidden.push((i, end));
                }
            }
        }
        if hidden.is_empty() {
            return text.to_string();
        }
        hidden.sort();
        let (mut out, mut at) = (String::with_capacity(text.len()), 0);
        for (start, end) in hidden {
            if start < at {
                at = at.max(end);
                continue;
            }
            out.push_str(&text[at..start]);
            out.push_str(SECRET);
            at = end;
        }
        out.push_str(&text[at..]);
        out
    }

    /// A log line with its secrets hidden: each string in it, so it stays JSON. An image's bytes and a thinking
    /// block's signature are left as they are (nothing in them reads as words, and the opaque-key shape would break
    /// them).
    pub fn mask_line(&self, line: &str) -> String {
        match serde_json::from_str::<Value>(line) {
            Ok(mut v) => {
                self.mask_value(&mut v, None);
                v.to_string()
            }
            Err(_) => self.mask(line),
        }
    }

    /// Each string in it hidden where it has a secret, and whole where its field's name says it's one
    /// (`{"api_key": "…"}`, boardsmith [23373]).
    pub fn mask_value(&self, v: &mut Value, key: Option<&str>) {
        match v {
            Value::String(s) if key.is_some_and(|k| secret_name(k) && worth_hiding(s)) => *s = SECRET.to_string(),
            Value::String(s) if !matches!(key, Some("data" | "signature")) => *s = self.mask(s),
            Value::Array(items) => items.iter_mut().for_each(|x| self.mask_value(x, None)),
            Value::Object(map) => map.iter_mut().for_each(|(k, x)| self.mask_value(x, Some(k))),
            _ => {}
        }
    }
}

/// The values in a secret's file, to hide: each `NAME=value`'s value (its quotes off), and each other line; those of
/// 8 or more characters, 200 at most.
pub fn file_values(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.strip_prefix("export ").unwrap_or(l).split_once('=') {
            Some((k, v)) if !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
                v.trim().trim_matches(|c| c == '"' || c == '\'').to_string()
            }
            _ => l.to_string(),
        })
        .filter(|v| v.len() >= SHORTEST_GIVEN)
        .take(200)
        .collect()
}

/// Where `pointman secrets run` notes what it gave a run (MB_RUN_LOGS, MB_RUN_ID), so its trace hides them.
pub fn masks_file(logs: &Path, run: i64) -> PathBuf {
    logs.join(format!("run-{run}.masks"))
}

/// Notes secrets a run was given, as hashes, in its masks file (owner-only).
#[cfg(unix)]
pub fn note_given(logs: &Path, run: i64, given: &[Hashed]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if given.is_empty() {
        return Ok(());
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(masks_file(logs, run))?;
    let mut text = String::new();
    for h in given {
        text.push_str(&serde_json::to_string(h).unwrap_or_default());
        text.push('\n');
    }
    f.write_all(text.as_bytes())
}

/// Windows: the masks file is owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
pub fn note_given(logs: &Path, run: i64, given: &[Hashed]) -> std::io::Result<()> {
    if given.is_empty() {
        return Ok(());
    }
    Err(crate::compat::not_yet(&format!("writing {} owner-only", masks_file(logs, run).display())))
}

/// What a run's masks file holds.
pub fn read_given(logs: &Path, run: i64) -> Vec<Hashed> {
    let text = std::fs::read_to_string(masks_file(logs, run)).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

// ---------------------------------------------------------------------------------------------------------- mapping

fn ts(ms: i64) -> Timestamp {
    Timestamp { seconds: ms.div_euclid(1000), nanos: (ms.rem_euclid(1000) * 1_000_000) as i32, ..Default::default() }
}

fn ms_of(stamp: &Value) -> Option<i64> {
    stamp.as_str().and_then(crate::usage::when).map(|s| (s * 1000.0).round() as i64)
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Words for an event: terminal colours out, secrets hidden, then cut to the limit.
fn words(text: &str, masker: &Masker) -> (String, bool) {
    let plain = shapes().ansi.replace_all(text, "");
    let masked = masker.mask(&plain);
    match masked.char_indices().nth(MAX_TEXT) {
        Some((i, _)) => (masked[..i].to_string(), true),
        None => (masked, false),
    }
}

/// A message's content as words: its text, an image as [image], a tool result's own content inside it.
fn content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|b| match b["type"].as_str() {
                _ if b.is_string() => b.as_str().unwrap_or_default().to_string(),
                Some("text") => b["text"].as_str().unwrap_or_default().to_string(),
                Some("image") => "[image]".into(),
                Some("document") => "[document]".into(),
                Some("tool_result") => content_text(&b["content"]),
                _ => b.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn tokens(usage: &Value) -> (Option<i64>, Option<i64>, Option<i64>) {
    let n = |k: &str| usage[k].as_i64();
    if !usage.is_object() {
        return (None, None, None);
    }
    // in is new input plus what it wrote to the cache; cached is what it read back (pointman-trace's runs.py)
    let input = match (n("input_tokens"), n("cache_creation_input_tokens")) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    };
    (input, n("output_tokens"), n("cache_read_input_tokens"))
}

/// The harness's notes left out: progress ticks with nothing in them for a reader.
const QUIET: [&str; 4] = ["thinking_tokens", "permission_check_status", "status", "keep_alive"];

/// A run's stream-json lines as its RunEvents, seq from 0. The same lines always give the same events, so a node
/// started later (or backfill) numbers them as the first did.
pub struct Mapper {
    run: i64,
    seq: i64,
    /// The time of the latest line that had one: a line without (a system note, a result) is then.
    at: i64,
    /// When the open turn began (its prompt), for its time.
    turn: Option<i64>,
    /// The session's running cost before the open turn, when known: Claude Code's `total_cost_usd` is the session's
    /// total, kept on `--resume`, so a turn's cost is the change.
    total: Option<f64>,
    /// Sessions' totals as runs before this one left them (backfill reads runs oldest first).
    totals: HashMap<String, f64>,
    session: Option<String>,
    /// Tool calls by id: their tool and when.
    calls: HashMap<String, (String, i64)>,
    model: Option<String>,
    /// Whether it read a line it knows (a Claude Code log's).
    pub known: bool,
}

impl Mapper {
    /// `start_ms` is when the run began (its first lines have no time of their own); `cost_before` its session's
    /// total then, when known (none for a new session).
    pub fn new(run: i64, start_ms: i64, cost_before: Option<f64>, totals: HashMap<String, f64>) -> Mapper {
        Mapper {
            run,
            seq: 0,
            at: start_ms,
            turn: None,
            total: cost_before,
            totals,
            session: None,
            calls: HashMap::new(),
            model: None,
            known: false,
        }
    }

    /// The next seq: how many events so far.
    pub fn seq(&self) -> i64 {
        self.seq
    }

    /// The session and its total after this run's last turn, for the runs after it.
    pub fn session_total(&self) -> Option<(String, f64)> {
        Some((self.session.clone()?, self.total?))
    }

    fn event(&mut self, kind: Kind, at: i64, parent: Option<&str>) -> pb::RunEvent {
        let e = pb::RunEvent {
            run: wire::run_id(self.run).into(),
            seq: self.seq,
            at: ts(at).into(),
            kind: kind.into(),
            parent_call: parent.map(|p| short(p, 128)),
            ..Default::default()
        };
        self.seq += 1;
        e
    }

    fn with_words(mut e: pb::RunEvent, text: &str, masker: &Masker) -> pb::RunEvent {
        let (text, cut) = words(text, masker);
        e.text = Some(text);
        e.cut = cut;
        e
    }

    /// One line of the log: its events.
    pub fn line(&mut self, line: &str, masker: &Masker) -> Vec<pb::RunEvent> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
        if let Some(at) = ms_of(&v["timestamp"]) {
            self.at = self.at.max(at);
        }
        if let (None, Some(s)) = (&self.session, v["session_id"].as_str()) {
            self.session = Some(s.to_string());
            if self.total.is_none() {
                self.total = self.totals.get(s).copied();
            }
        }
        let at = self.at;
        let parent = v["parent_tool_use_id"].as_str().map(str::to_string);
        let parent = parent.as_deref();
        match v["type"].as_str() {
            Some("user") => {
                self.known = true;
                self.user(&v, at, parent, masker)
            }
            Some("assistant") => {
                self.known = true;
                self.assistant(&v, at, parent, masker)
            }
            Some("result") => {
                self.known = true;
                vec![self.result(&v, masker)]
            }
            Some("system") => {
                self.known = true;
                let subtype = v["subtype"].as_str().unwrap_or_default();
                if v["hook_name"] == "SessionStart:startup" && self.total.is_none() {
                    self.total = Some(0.0); // a new session: nothing was spent in it before
                }
                if QUIET.contains(&subtype) {
                    return vec![];
                }
                let error = subtype == "api_retry" || v["exit_code"].as_i64().is_some_and(|c| c != 0);
                let mut e = Self::with_words(self.event(Kind::KIND_SYSTEM, at, parent), &system_text(&v), masker);
                e.error = error;
                vec![e]
            }
            Some("rate_limit_event") => {
                let info = &v["rate_limit_info"];
                let mut e = self.event(Kind::KIND_SYSTEM, at, parent);
                e = Self::with_words(e, &json!({"rate_limit": info}).to_string(), masker);
                e.error = info["status"] == "rejected";
                vec![e]
            }
            // partial messages (a live session's), tools' heartbeats, control answers: their whole lines follow
            _ => vec![],
        }
    }

    fn user(&mut self, v: &Value, at: i64, parent: Option<&str>, masker: &Masker) -> Vec<pb::RunEvent> {
        let content = &v["message"]["content"];
        let mut out = vec![];
        let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
        for b in blocks.iter().filter(|b| b["type"] == "tool_result") {
            let call = b["tool_use_id"].as_str().unwrap_or_default();
            let (tool, since) = self.calls.get(call).cloned().unzip();
            let mut e =
                Self::with_words(self.event(Kind::KIND_TOOL_RESULT, at, parent), &content_text(&b["content"]), masker);
            e.call = Some(short(call, 128));
            e.tool = tool.map(|t| short(&t, 256));
            e.error = b["is_error"] == true;
            e.ms = since.map(|s| (at - s).max(0));
            out.push(e);
        }
        let said: Vec<&Value> = blocks.iter().filter(|b| b["type"] != "tool_result").collect();
        let prompt = match content {
            Value::String(s) => Some(s.clone()),
            Value::Array(_) if !said.is_empty() => {
                Some(content_text(&Value::Array(said.into_iter().cloned().collect())))
            }
            _ => None,
        };
        if let Some(text) = prompt {
            if parent.is_none() && self.turn.is_none() {
                self.turn = Some(at);
            }
            out.push(Self::with_words(self.event(Kind::KIND_PROMPT, at, parent), &text, masker));
        }
        out
    }

    fn assistant(&mut self, v: &Value, at: i64, parent: Option<&str>, masker: &Masker) -> Vec<pb::RunEvent> {
        let msg = &v["message"];
        if let Some(m) = msg["model"].as_str() {
            self.model = Some(short(m, 128));
        }
        if parent.is_none() && self.turn.is_none() {
            self.turn = Some(at);
        }
        let request = v["request_id"].as_str().or(msg["id"].as_str()).map(|r| short(r, 128));
        let (tokens_in, tokens_out, tokens_cached) = tokens(&msg["usage"]);
        let mut out = vec![];
        for b in msg["content"].as_array().map(Vec::as_slice).unwrap_or_default() {
            let e = match b["type"].as_str() {
                Some("text") => {
                    let text = b["text"].as_str().unwrap_or_default();
                    if text.is_empty() {
                        continue;
                    }
                    Self::with_words(self.event(Kind::KIND_TEXT, at, parent), text, masker)
                }
                Some("thinking") => {
                    // a redacted thought is empty, with only its signature: nothing to read
                    let text = b["thinking"].as_str().unwrap_or_default();
                    if text.is_empty() {
                        continue;
                    }
                    Self::with_words(self.event(Kind::KIND_THINKING, at, parent), text, masker)
                }
                Some("tool_use") | Some("server_tool_use") => {
                    let (id, name) = (b["id"].as_str().unwrap_or_default(), b["name"].as_str().unwrap_or_default());
                    self.calls.insert(id.to_string(), (name.to_string(), at));
                    // masked as JSON first, as the log's copy is: a secret with a quote in it is escaped once it's
                    // text, and its hash wouldn't match there
                    let mut input = b["input"].clone();
                    masker.mask_value(&mut input, None);
                    let mut e =
                        Self::with_words(self.event(Kind::KIND_TOOL_CALL, at, parent), &input.to_string(), masker);
                    e.tool = Some(short(name, 256));
                    e.call = Some(short(id, 128));
                    e
                }
                _ => continue,
            };
            out.push(pb::RunEvent {
                model: self.model.clone(),
                request: request.clone(),
                tokens_in,
                tokens_out,
                tokens_cached,
                ..e
            });
        }
        out
    }

    fn result(&mut self, v: &Value, masker: &Masker) -> pb::RunEvent {
        let took = v["duration_ms"].as_i64().filter(|n| *n >= 0);
        let turn = self.turn.take();
        let at = match (turn, took) {
            (Some(t), Some(d)) => self.at.max(t + d),
            _ => self.at,
        };
        self.at = at;
        let mut e = self.event(Kind::KIND_TURN_END, at, None);
        let (tokens_in, tokens_out, tokens_cached) = tokens(&v["usage"]);
        (e.tokens_in, e.tokens_out, e.tokens_cached) = (tokens_in, tokens_out, tokens_cached);
        e.model = self.model.clone();
        e.ms = took.or(turn.map(|t| (at - t).max(0)));
        if let Some(total) = v["total_cost_usd"].as_f64() {
            // a total below the one before is a session begun again: all of it is this turn's
            e.cost_usd = self.total.map(|before| {
                let own = if total >= before { total - before } else { total };
                (own * 1e6).round() / 1e6
            });
            self.total = Some(total);
        }
        e.error = v["is_error"] == true || v["subtype"].as_str().is_some_and(|s| s != "success");
        if e.error {
            let why = match v["result"].as_str() {
                Some(r) if !r.is_empty() => r.to_string(),
                _ => v["errors"].as_array().map(|a| content_text(&Value::Array(a.clone()))).unwrap_or_default(),
            };
            if !why.is_empty() {
                e = Self::with_words(e, &why, masker);
            }
        }
        e
    }
}

/// A system note in words: its JSON less what every line has, and an init's tools, which are hundreds.
fn system_text(v: &Value) -> String {
    let mut v = v.clone();
    if let Some(m) = v.as_object_mut() {
        for k in ["type", "uuid", "session_id"] {
            m.remove(k);
        }
        if m.get("subtype").is_some_and(|s| s == "init") {
            let tools = m.remove("tools").and_then(|t| t.as_array().map(Vec::len)).unwrap_or(0);
            for k in ["slash_commands", "skills", "agents", "plugins", "output_style"] {
                m.remove(k);
            }
            m.insert("tools".into(), json!(tools));
        }
    }
    v.to_string()
}

// ---------------------------------------------------------------------------------------------------------- reading

/// A run's log files, oldest first: the parts before (a move's `run-N-1.json`, a restart's `run-N-restarted.json`, a
/// start again's `run-N-stuck.json`), by when each was last written, then `run-N.json`, the one going on.
pub fn parts(logs: &Path, run: i64, names: Option<&[String]>) -> Vec<PathBuf> {
    let prefix = format!("run-{run}-");
    let listed: Vec<String> = match names {
        Some(n) => n.to_vec(),
        None => std::fs::read_dir(logs)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default(),
    };
    let mut before: Vec<(SystemTime, PathBuf)> = listed
        .iter()
        .filter(|n| n.starts_with(&prefix) && n.ends_with(".json"))
        .filter(|n| {
            let mid = &n[prefix.len()..n.len() - 5];
            mid == "restarted" || mid == "stuck" || (!mid.is_empty() && mid.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|n| {
            let p = logs.join(n);
            Some((p.metadata().and_then(|m| m.modified()).ok()?, p))
        })
        .collect();
    before.sort();
    let mut out: Vec<PathBuf> = before.into_iter().map(|(_, p)| p).collect();
    let now = logs.join(format!("run-{run}.json"));
    if now.exists() {
        out.push(now);
    }
    out
}

/// A run's lines as they're written: the parts before it whole, then the one going on as it grows, and the next one
/// when a part ends (it's renamed, and a new `run-N.json` begins).
struct Reader {
    current: PathBuf,
    before: VecDeque<PathBuf>,
    open: Option<(std::fs::File, u64)>,
    rest: Vec<u8>,
}

impl Reader {
    fn new(logs: &Path, run: i64) -> Reader {
        let current = logs.join(format!("run-{run}.json"));
        let before = parts(logs, run, None).into_iter().filter(|p| *p != current).collect();
        Reader { current, before, open: None, rest: vec![] }
    }

    /// Whole lines written since the last look; at a part's end (or `all`), its last line without its newline too.
    fn lines(&mut self, all: bool) -> Vec<String> {
        let mut out = vec![];
        while let Some(p) = self.before.pop_front() {
            let mut bytes = std::fs::read(&p).unwrap_or_default();
            if !bytes.ends_with(b"\n") {
                bytes.push(b'\n');
            }
            split(&mut Vec::new(), &bytes, &mut out);
        }
        loop {
            if self.open.is_none() {
                match std::fs::File::open(&self.current) {
                    Ok(f) => {
                        let ino = f.metadata().map(|m| m.ino()).unwrap_or(0);
                        self.open = Some((f, ino));
                    }
                    Err(_) => break,
                }
            }
            let Some((f, ino)) = &mut self.open else { break };
            let mut more = vec![];
            let _ = f.read_to_end(&mut more);
            split(&mut self.rest, &more, &mut out);
            // renamed (a part before now) and a new part begun: this one's done
            let now = std::fs::metadata(&self.current).map(|m| m.ino()).ok();
            if now.is_some_and(|n| n != *ino) {
                self.flush(&mut out);
                self.open = None;
                continue;
            }
            break;
        }
        if all {
            self.flush(&mut out);
        }
        out
    }

    fn flush(&mut self, out: &mut Vec<String>) {
        if !self.rest.is_empty() {
            out.push(String::from_utf8_lossy(&std::mem::take(&mut self.rest)).into_owned());
        }
    }
}

fn split(rest: &mut Vec<u8>, more: &[u8], out: &mut Vec<String>) {
    rest.extend_from_slice(more);
    let mut start = 0;
    while let Some(i) = rest[start..].iter().position(|b| *b == b'\n') {
        let line = &rest[start..start + i];
        if !line.iter().all(u8::is_ascii_whitespace) {
            out.push(String::from_utf8_lossy(line).into_owned());
        }
        start += i + 1;
    }
    rest.drain(..start);
}

/// The run's whole log, masked, gzipped (with no time in its header, so the same log is the same bytes).
pub fn gzip_log(logs: &Path, run: i64, masker: &Masker, out: &Path) -> std::io::Result<u64> {
    let f = std::fs::File::create(out)?;
    let mut gz = flate2::GzBuilder::new().mtime(0).write(f, flate2::Compression::default());
    // A part is streamed a line at a time: reading a whole part (100 MB or more for a long run) at once
    // held its full size in memory on top of the lines split out of it (MB-1248).
    for p in parts(logs, run, None) {
        let mut reader = std::io::BufReader::new(std::fs::File::open(&p)?);
        let mut line = Vec::new();
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            gz.write_all(masker.mask_line(&String::from_utf8_lossy(&line)).as_bytes())?;
            gz.write_all(b"\n")?;
        }
    }
    let mut f = gz.finish()?;
    f.flush()?;
    Ok(f.seek(SeekFrom::End(0))?)
}

// ---------------------------------------------------------------------------------------------------------- sending

/// How a send went wrong.
#[derive(Debug)]
pub enum Failed {
    /// Try again later: no connection, a 5xx, a 429.
    Again(String),
    /// Core has fewer events than the node took it to (409): start the run's trace over, from core's last.
    Behind(String),
    /// Core won't take this run's trace (400, 403, 404): it's dropped, and why logged.
    Refused(String),
}

/// A run's events not yet in core, and core's last seq once known.
#[derive(Default)]
pub struct Outbox {
    pub pending: VecDeque<pb::RunEvent>,
    /// Unknown until core answers once: then the first send is the run's first event alone, whose answer says.
    pub acked: Option<i64>,
    /// Since when the first event not yet sent has waited.
    waiting: Option<Instant>,
    /// What the run is doing as of the lines read (its activity and steps), and what core has of it.
    pub doing: Option<(String, u64)>,
    told: Option<(String, u64)>,
    /// A wait between one batch and the next (backfill's pace).
    pub pause: Duration,
}

impl Outbox {
    pub fn push(&mut self, events: Vec<pb::RunEvent>) {
        if self.pending.is_empty() && !events.is_empty() {
            self.waiting = Some(Instant::now());
        }
        self.pending.extend(events);
    }

    fn drop_acked(&mut self) {
        if let Some(last) = self.acked {
            while self.pending.front().is_some_and(|e| e.seq <= last) {
                self.pending.pop_front();
            }
        }
        if self.pending.is_empty() {
            self.waiting = None;
        }
    }

    /// Whether what's waiting should go now: a batch's worth, the first of it waited SEND_EVERY, or all of it at the
    /// end.
    pub fn due(&self, all: bool) -> bool {
        self.due_at(all, Instant::now())
    }

    fn due_at(&self, all: bool, now: Instant) -> bool {
        !self.pending.is_empty()
            && (all
                || self.acked.is_none()
                || self.pending.len() >= BATCH
                || self.waiting.is_none_or(|t| now.duration_since(t) >= SEND_EVERY))
    }

    /// The next batch: the first event alone while core's last isn't known, else up to BATCH events in BATCH_BYTES.
    fn batch(&self) -> Vec<pb::RunEvent> {
        if self.acked.is_none() {
            return self.pending.front().cloned().into_iter().collect();
        }
        let mut out = vec![];
        let mut bytes = 0;
        for e in self.pending.iter().take(BATCH) {
            let n = serde_json::to_vec(e).map_or(0, |b| b.len());
            if !out.is_empty() && bytes + n > BATCH_BYTES {
                break;
            }
            bytes += n;
            out.push(e.clone());
        }
        out
    }

    /// Sends what's due, batch after batch, until it's all gone (or not `all`, the batches that are full). An answer
    /// whose last doesn't cover the batch is no progress: Again, so the caller waits before it sends from core's last
    /// + 1, never the same batch at once (boardsmith, [23584]).
    pub async fn send(&mut self, core: &dyn TraceCore, ws: &str, run: i64, all: bool) -> Result<(), Failed> {
        self.drop_acked();
        while self.due(all) {
            let batch = self.batch();
            let want = batch.last().map_or(0, |e| e.seq);
            let doing = self.doing.clone().filter(|d| self.told.as_ref() != Some(d));
            let last = core.append(ws, run, batch, doing.clone()).await?;
            if doing.is_some() {
                self.told = doing;
            }
            self.acked = Some(self.acked.map_or(last, |a| a.max(last)));
            self.drop_acked();
            if last < want {
                return Err(Failed::Again(format!("core's last for run {run} is {last}, not {want}: no progress")));
            }
            if !all && self.pending.len() < BATCH {
                break;
            }
            if !self.pending.is_empty() && !self.pause.is_zero() {
                tokio::time::sleep(self.pause).await;
            }
        }
        Ok(())
    }
}

/// How extensions hear what runs are doing (`agent.run`, EXT-198): a run's message from its agent's records as it
/// starts (None: no agent's), and where each goes.
pub struct Tell {
    pub who: Box<dyn Fn(i64) -> Option<wire::AgentRunRequest> + Send + Sync>,
    pub send: Box<dyn Fn(&wire::AgentRunRequest) + Send + Sync>,
}

/// A run going here, as extensions hear of it: its message, what it's doing now, and what they last heard and when.
struct Told {
    run: wire::AgentRunRequest,
    now: (String, u64),
    heard: Option<(String, u64)>,
    at: Option<Instant>,
}

impl Told {
    /// What they hear now, if anything: the first at once, then a change once TELL_EVERY has passed since the last.
    fn due(&mut self, now: Instant) -> Option<wire::AgentRunRequest> {
        if self.heard.as_ref() == Some(&self.now) || self.at.is_some_and(|at| now.duration_since(at) < TELL_EVERY) {
            return None;
        }
        (self.heard, self.at) = (Some(self.now.clone()), Some(now));
        Some(self.message(wire::agent_run_request::State::STATE_WORKING))
    }

    fn message(&self, state: wire::agent_run_request::State) -> wire::AgentRunRequest {
        let steps = self.now.1.min(i32::MAX as u64) as i32;
        wire::AgentRunRequest { state: state.into(), activity: self.now.0.clone(), steps, ..self.run.clone() }
    }
}

/// A run's activity as it goes to core: masked as its events are, ACTIVITY_MAX characters at most.
fn doing_text(seen: &Seen, masker: &Masker) -> String {
    masker.mask(seen.activity.as_deref().unwrap_or_default()).chars().take(ACTIVITY_MAX).collect()
}

/// A call's answer, on its way.
pub type Fut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// What a trace sends to core: the node's stream (or the CLI's HTTPS), through [`Files`] in both.
pub trait TraceCore: Send + Sync {
    /// AppendRunEvents, with what the run is doing when that changed: core's last seq for the run.
    fn append<'a>(
        &'a self,
        ws: &'a str,
        run: i64,
        events: Vec<pb::RunEvent>,
        doing: Option<(String, u64)>,
    ) -> Fut<'a, Result<i64, Failed>>;
    /// The gzipped log into the workspace, then AttachRunLog.
    fn attach<'a>(&'a self, ws: &'a str, run: i64, gz: &'a Path) -> Fut<'a, Result<(), Failed>>;
    /// The workspace the node is in (GetMe).
    fn workspace(&self) -> Fut<'_, Result<String, Failed>>;
}

fn failed(method: &str, status: u16, out: &Value) -> Failed {
    let why = format!(
        "{method} {status}: {}",
        out["message"].as_str().or(out["error"]["message"].as_str()).unwrap_or(&out.to_string())
    );
    match status {
        409 => Failed::Behind(why),
        429 | 500.. => Failed::Again(why),
        _ => Failed::Refused(why),
    }
}

/// A typed call by its method's name (`TraceService.AppendRunEvents`), routed by its doors (cli/doors.rs), as the
/// node's other typed calls are.
async fn typed(files: &Files, method: &str, req: &Value) -> Result<(u16, Value), Failed> {
    let d = crate::cli::typed::door_of(method).map_err(|e| Failed::Refused(format!("{e:#}")))?;
    let (path, query) = crate::cli::typed::route(d, req, &[]).map_err(|e| Failed::Refused(format!("{e:#}")))?;
    let body = (d.place == "body").then_some(req);
    files.call(&d.http, &format!("{path}{query}"), body).await.map_err(|e| Failed::Again(format!("{method}: {e:#}")))
}

impl TraceCore for Files {
    fn append<'a>(
        &'a self,
        ws: &'a str,
        run: i64,
        events: Vec<pb::RunEvent>,
        doing: Option<(String, u64)>,
    ) -> Fut<'a, Result<i64, Failed>> {
        Box::pin(async move {
            let (activity, steps) = doing.map(|(a, n)| (a, n.min(i32::MAX as u64) as i32)).unzip();
            let req = wire::to_json(&pb::AppendRunEventsRequest {
                workspace: pb::WorkspaceRef { id: ws.to_string(), ..Default::default() }.into(),
                run: wire::run_id(run).into(),
                events,
                activity,
                steps,
                ..Default::default()
            });
            let (status, out) = typed(self, "TraceService.AppendRunEvents", &req).await?;
            if status >= 300 {
                return Err(failed("AppendRunEvents", status, &out));
            }
            let last = &out["last"];
            last.as_i64()
                .or(last.as_str().and_then(|s| s.parse().ok()))
                .or(last.is_null().then_some(0))
                .ok_or_else(|| Failed::Again(format!("AppendRunEvents: no last in {out}")))
        })
    }

    fn attach<'a>(&'a self, ws: &'a str, run: i64, gz: &'a Path) -> Fut<'a, Result<(), Failed>> {
        Box::pin(async move {
            let sha = self
                .upload_to_workspace(ws, gz, Some("application/gzip"))
                .await
                .map_err(|e| Failed::Again(format!("uploading run {run}'s log: {e:#}")))?;
            let req = wire::to_json(&pb::AttachRunLogRequest {
                workspace: pb::WorkspaceRef { id: ws.to_string(), ..Default::default() }.into(),
                run: wire::run_id(run).into(),
                sha256: sha,
                ..Default::default()
            });
            let (status, out) = typed(self, "TraceService.AttachRunLog", &req).await?;
            match status {
                s if s < 300 => Ok(()),
                // tried again, never dropped (MB-662: the object store refused writes for an hour), but for a run
                // core doesn't have
                404 => Err(failed("AttachRunLog", 404, &out)),
                s => Err(match failed("AttachRunLog", s, &out) {
                    Failed::Behind(w) | Failed::Refused(w) | Failed::Again(w) => Failed::Again(w),
                }),
            }
        })
    }

    fn workspace(&self) -> Fut<'_, Result<String, Failed>> {
        Box::pin(async move {
            let (status, out) = typed(self, "MeService.GetMe", &json!({})).await?;
            if status >= 300 {
                return Err(failed("GetMe", status, &out));
            }
            out["me"]["workspaces"][0]["id"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| Failed::Again(format!("GetMe: no workspace in {out}")))
        })
    }
}

/// A wait that doubles each time, up to its most.
struct Backoff {
    next: Duration,
    most: Duration,
}

impl Backoff {
    fn new(most: Duration) -> Backoff {
        // POINTMAN_TRACE_RETRY_MS (tests): the first wait, so a stalled run's ten tries take seconds
        let first =
            std::env::var("POINTMAN_TRACE_RETRY_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis);
        Backoff { next: first.unwrap_or(RETRY_FIRST), most }
    }

    async fn wait(&mut self) {
        tokio::time::sleep(self.next).await;
        self.next = (self.next * 2).min(self.most);
    }
}

// ---------------------------------------------------------------------------------------------------------- runs

/// What `run-N.trace` keeps while a run's trace isn't finished in core, for a node started later to finish it.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Mark {
    /// Its session's running cost when it began, as the run's meta had it.
    #[serde(default)]
    cost_before: Option<f64>,
    /// When it began.
    #[serde(default)]
    start_ms: i64,
    /// The run is over: only what's left, and its log.
    #[serde(default)]
    ended: bool,
}

fn mark_file(logs: &Path, run: i64) -> PathBuf {
    logs.join(format!("run-{run}.trace"))
}

fn read_mark(logs: &Path, run: i64) -> Option<Mark> {
    serde_json::from_slice(&std::fs::read(mark_file(logs, run)).ok()?).ok()
}

fn write_mark(logs: &Path, run: i64, mark: &Mark) {
    let _ = std::fs::write(mark_file(logs, run), serde_json::to_vec(mark).unwrap_or_default());
}

/// Runs whose traces are done, one id a line: backfill skips them.
fn done_file(logs: &Path) -> PathBuf {
    logs.join("traces-done")
}

fn note_done(logs: &Path, run: i64) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(done_file(logs)) {
        let _ = writeln!(f, "{run}");
    }
}

fn read_done(logs: &Path) -> HashSet<i64> {
    std::fs::read_to_string(done_file(logs)).unwrap_or_default().lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// One run being traced.
struct Going {
    ended: AtomicBool,
    woken: tokio::sync::Notify,
}

/// The node's traces: a task per run that's going, each following its log.
pub struct Traces {
    logs: PathBuf,
    core: OnceLock<Arc<dyn TraceCore>>,
    ready: tokio::sync::Notify,
    ws: Mutex<Option<String>>,
    going: Mutex<HashMap<i64, Arc<Going>>>,
    tell: OnceLock<Tell>,
    /// the runs going here, as extensions hear of them (None: no agent's)
    told: Mutex<HashMap<i64, Option<Told>>>,
}

impl Traces {
    pub fn new(logs: PathBuf) -> Arc<Traces> {
        Arc::new(Traces {
            logs,
            core: OnceLock::new(),
            ready: tokio::sync::Notify::new(),
            ws: Mutex::default(),
            going: Mutex::default(),
            tell: OnceLock::new(),
            told: Mutex::default(),
        })
    }

    /// How traces reach core, once the node has it (its stream, and its token for the log's bytes).
    pub fn set_core(&self, core: Arc<dyn TraceCore>) {
        if self.core.set(core).is_ok() {
            self.ready.notify_waiters();
        }
    }

    /// How extensions hear what the runs are doing (`agent.run`).
    pub fn set_tell(&self, tell: Tell) {
        let _ = self.tell.set(tell);
    }

    /// Extensions hear what run `run` is doing: as its trace first reads it, `doing` its newest (None: only what's
    /// held back, once due), and as it `ended`, once.
    fn tell(&self, run: i64, doing: Option<(String, u64)>, ended: bool) {
        let Some(tell) = self.tell.get() else { return };
        let due = {
            let mut told = self.told.lock().unwrap();
            if !ended && !told.contains_key(&run) {
                let first = (tell.who)(run).map(|m| Told { run: m, now: Default::default(), heard: None, at: None });
                told.insert(run, first);
            }
            let Some(Some(t)) = told.get_mut(&run) else {
                if ended {
                    told.remove(&run); // a run of no agent's is forgotten as it ends
                }
                return;
            };
            if let Some(d) = doing {
                t.now = d;
            }
            match ended {
                true => told.remove(&run).flatten().map(|t| t.message(wire::agent_run_request::State::STATE_ENDED)),
                false => t.due(Instant::now()),
            }
        };
        if let Some(m) = due {
            (tell.send)(&m);
        }
    }

    async fn core(&self) -> Arc<dyn TraceCore> {
        loop {
            let ready = self.ready.notified();
            if let Some(c) = self.core.get() {
                return c.clone();
            }
            ready.await;
        }
    }

    async fn workspace(&self, core: &dyn TraceCore) -> String {
        let mut wait = Backoff::new(RETRY_MOST);
        loop {
            if let Some(ws) = self.ws.lock().unwrap().clone() {
                return ws;
            }
            match core.workspace().await {
                Ok(ws) => {
                    *self.ws.lock().unwrap() = Some(ws.clone());
                    return ws;
                }
                Err(e) => debug!("traces: the workspace: {e:?}"),
            }
            wait.wait().await;
        }
    }

    /// What a run runs with: the values named as secrets are noted, as hashes, for its trace to hide (each part's,
    /// since a part on another account has that account's token).
    pub fn note_env(&self, run: i64, env: &[(String, String)]) {
        // a node started later is given them again: only those not noted already
        let known = read_given(&self.logs, run);
        let fresh: Vec<Hashed> = given_values(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .into_iter()
            .filter(|v| !known.iter().any(|k| k.n == v.len() && k.matches(v)))
            .map(Hashed::of)
            .collect();
        if let Err(e) = note_given(&self.logs, run, &fresh) {
            warn!("run {run}: noting its secrets for its trace: {e}");
        }
    }

    /// Secrets a run was given otherwise (a file `save_secret` wrote for its agent), noted as hashes for its trace.
    pub fn note_values(&self, run: i64, values: &[String]) {
        let known = read_given(&self.logs, run);
        let fresh: Vec<Hashed> = values
            .iter()
            .filter(|v| !known.iter().any(|k| k.n == v.len() && k.matches(v)))
            .map(|v| Hashed::of(v))
            .collect();
        if let Err(e) = note_given(&self.logs, run, &fresh) {
            warn!("run {run}: noting a saved secret for its trace: {e}");
        }
    }

    /// A run starts here, or a node started later picks it up: its trace follows its log until [`Traces::ended`], and
    /// says what it's doing as its `spec` reads it. `cost_before` is its session's total when it began, when known.
    pub fn follow(self: &Arc<Self>, run: i64, cost_before: Option<f64>, spec: &'static dyn HarnessSpec) {
        let mark = read_mark(&self.logs, run).unwrap_or(Mark { cost_before, start_ms: now_ms(), ended: false });
        write_mark(&self.logs, run, &mark);
        self.start(run, mark, Some(spec));
    }

    /// Its run is over: what's left goes, then its log.
    pub fn ended(&self, run: i64) {
        if let Some(mut mark) = read_mark(&self.logs, run) {
            mark.ended = true;
            write_mark(&self.logs, run, &mark);
        }
        let going = self.going.lock().unwrap().get(&run).cloned();
        match going {
            Some(g) => {
                g.ended.store(true, Ordering::SeqCst);
                g.woken.notify_one();
            }
            None => self.tell(run, None, true), // its trace stopped early: extensions still hear it ended
        }
    }

    /// At the node's start, after the runs going on are picked up: the traces left unfinished (their run ended, and
    /// the node went before its trace was all in core) are finished.
    pub fn finish_left(self: &Arc<Self>) {
        let Ok(entries) = std::fs::read_dir(&self.logs) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(run) =
                name.strip_prefix("run-").and_then(|n| n.strip_suffix(".trace")).and_then(|n| n.parse().ok())
            else {
                continue;
            };
            if self.going.lock().unwrap().contains_key(&run) {
                continue;
            }
            // the runs going on were picked up first: one that wasn't is over here
            let mut mark = read_mark(&self.logs, run).unwrap_or_default();
            mark.ended = true;
            info!("run {run}: finishing its trace, which the node before didn't");
            self.start(run, mark, None);
        }
    }

    fn start(self: &Arc<Self>, run: i64, mark: Mark, spec: Option<&'static dyn HarnessSpec>) {
        let going = Arc::new(Going { ended: AtomicBool::new(mark.ended), woken: tokio::sync::Notify::new() });
        if self.going.lock().unwrap().insert(run, going.clone()).is_some() {
            return; // followed already
        }
        let me = self.clone();
        tokio::spawn(async move {
            me.trace(run, mark, going.clone(), spec).await;
            me.going.lock().unwrap().remove(&run);
            if going.ended.load(Ordering::SeqCst) {
                me.tell(run, None, true);
            }
        });
    }

    /// One run's trace, to its end: its events as its log grows, with what it's doing (when its spec is known), then
    /// its log.
    async fn trace(&self, run: i64, mark: Mark, going: Arc<Going>, spec: Option<&'static dyn HarnessSpec>) {
        let core = self.core().await;
        let ws = self.workspace(core.as_ref()).await;
        // tries in a row without progress, across starting over: at STALLS the run waits for the next pass
        let (mut stalls, mut wait) = (0, Backoff::new(RETRY_MOST));
        'over: loop {
            let mut reader = Reader::new(&self.logs, run);
            let mut mapper = Mapper::new(run, mark.start_ms, mark.cost_before, HashMap::new());
            let mut out = Outbox::default();
            let mut masker = Masker::default();
            let mut seen = spec.map(Seen::new);
            loop {
                let ended = going.ended.load(Ordering::SeqCst);
                masker.add(read_given(&self.logs, run));
                for line in reader.lines(ended) {
                    out.push(mapper.line(&line, &masker));
                    if let Some(s) = seen.as_mut() {
                        if s.take(&line) {
                            out.doing = Some((doing_text(s, &masker), s.steps));
                        }
                    }
                }
                self.tell(run, out.doing.clone(), ended);
                let before = out.acked;
                let sent = out.send(core.as_ref(), &ws, run, ended).await;
                if out.acked.unwrap_or(-1) > before.unwrap_or(-1) {
                    (stalls, wait) = (0, Backoff::new(RETRY_MOST));
                }
                match sent {
                    Ok(()) => {}
                    Err(Failed::Again(why) | Failed::Behind(why)) if stalls + 1 >= STALLS => {
                        // its mark stays: a node started later finishes it (finish_left)
                        warn!(
                            "run {run}: its trace made no progress in {STALLS} tries ({why}); left for the next pass"
                        );
                        return;
                    }
                    Err(Failed::Again(why)) => {
                        stalls += 1;
                        debug!("run {run}: its trace waits: {why}");
                        wait.wait().await;
                        continue;
                    }
                    Err(Failed::Behind(why)) => {
                        stalls += 1;
                        warn!("run {run}: core has less of its trace than the node took it to ({why}); starting over");
                        wait.wait().await;
                        continue 'over;
                    }
                    Err(Failed::Refused(why)) => {
                        warn!("run {run}: its trace isn't kept: {why}");
                        let _ = std::fs::remove_file(mark_file(&self.logs, run));
                        return;
                    }
                }
                if ended && out.pending.is_empty() {
                    break 'over;
                }
                tokio::select! {
                    _ = going.woken.notified() => {}
                    _ = tokio::time::sleep(TICK) => {}
                }
            }
        }
        // its whole log, masked and gzipped, attached however long that takes
        let mut masker = Masker::default();
        masker.add(read_given(&self.logs, run));
        let gz = self.logs.join(format!("run-{run}.log.gz"));
        let mut wait = Backoff::new(ATTACH_MOST);
        // gzipped until it has been once, then every retry sends that file: a retry used to read every part again
        // (whole, at 100 MB or more each) for a log that had ended (MB-1248)
        let mut gzipped = false;
        let mut tries = 0u32;
        loop {
            if !gzipped {
                let made = {
                    let (logs, masker, gz) = (self.logs.clone(), masker.clone(), gz.clone());
                    tokio::task::spawn_blocking(move || gzip_log(&logs, run, &masker, &gz)).await
                };
                match made {
                    Ok(Ok(_)) => gzipped = true,
                    Ok(Err(e)) => warn!("run {run}: gzipping its log: {e}"),
                    Err(e) => warn!("run {run}: gzipping its log: {e}"),
                }
            }
            match core.attach(&ws, run, &gz).await {
                Ok(()) => break,
                Err(Failed::Refused(why)) => {
                    warn!("run {run}: its log isn't kept: {why}");
                    break;
                }
                Err(Failed::Again(why) | Failed::Behind(why)) => {
                    // the first try and every tenth at warn, so the journal names the fault (MB-1248); the rest at debug
                    tries += 1;
                    if tries == 1 || tries % 10 == 0 {
                        warn!("run {run}: its log isn't in core yet (try {tries}, retried): {why}");
                    } else {
                        debug!("run {run}: its log waits: {why}");
                    }
                    wait.wait().await;
                }
            }
        }
        let _ = std::fs::remove_file(&gz);
        let _ = std::fs::remove_file(mark_file(&self.logs, run));
        let _ = std::fs::remove_file(masks_file(&self.logs, run));
        note_done(&self.logs, run);
        info!("run {run}: its trace is in core");
    }
}

// ---------------------------------------------------------------------------------------------------------- backfill

/// What `pointman traces backfill` did.
#[derive(Debug, Default, PartialEq)]
pub struct Backfilled {
    pub runs: usize,
    pub events: i64,
    pub skipped: usize,
    pub failed: usize,
}

/// The runs' logs already on disk, sent oldest first (by run number), each as a node would have sent it: its events
/// from core's last, then its log. Runs whose traces are done (traces-done) or going on are skipped, as are logs
/// with no Claude Code lines (Codex's). `since` is Unix ms; `pause` is the wait between batches.
pub async fn backfill(
    core: &dyn TraceCore,
    logs: &Path,
    since: Option<i64>,
    pause: Duration,
    say: &(dyn Fn(&str) + Send + Sync),
) -> Backfilled {
    let mut done = Backfilled::default();
    let names: Vec<String> = std::fs::read_dir(logs)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let mut runs: Vec<i64> =
        names.iter().filter_map(|n| n.strip_prefix("run-")?.strip_suffix(".json")?.parse().ok()).collect();
    runs.sort();
    let finished = read_done(logs);
    let ws = loop {
        match core.workspace().await {
            Ok(ws) => break ws,
            Err(e) => {
                say(&format!("the workspace: {e:?}; trying again"));
                tokio::time::sleep(RETRY_MOST.min(Duration::from_secs(5))).await;
            }
        }
    };
    let mut totals: HashMap<String, f64> = HashMap::new();
    for run in runs {
        let files = parts(logs, run, Some(names.as_slice()));
        let Some(last) = files.last() else { continue };
        let modified = last.metadata().and_then(|m| m.modified()).ok();
        let modified_ms = modified.and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        let going = logs.join(format!("run-{run}.meta.json")).exists() || mark_file(logs, run).exists();
        let mut masker = Masker::default();
        masker.add(read_given(logs, run));
        // every run's lines, even those skipped, for the sessions' totals the runs after them start from
        let born = files.first().and_then(|p| p.metadata().ok()).map_or(modified_ms, |m| {
            m.created()
                .ok()
                .and_then(|c| c.duration_since(UNIX_EPOCH).ok())
                .map_or(modified_ms, |d| d.as_millis() as i64)
        });
        let mut mapper = Mapper::new(run, born, None, totals.clone());
        let mut out = Outbox::default();
        let mut reader = Reader { current: PathBuf::new(), before: files.into(), open: None, rest: vec![] };
        for line in reader.lines(true) {
            out.push(mapper.line(&line, &masker));
        }
        if let Some((s, t)) = mapper.session_total() {
            totals.insert(s, t);
        }
        if finished.contains(&run)
            || going
            || since.is_some_and(|s| modified_ms < s)
            || !mapper.known
            || out.pending.is_empty()
        {
            done.skipped += 1;
            continue;
        }
        let events = mapper.seq();
        out.pause = pause;
        let mut wait = Backoff::new(RETRY_MOST);
        // from core's last (the first event alone says it), then the rest, paced; a core that's down is waited for,
        // STALLS tries in a row at most, and then the run is left for the next backfill
        let mut stalls = 0;
        let sent = loop {
            let before = out.acked;
            let sent = out.send(core, &ws, run, true).await;
            if out.acked.unwrap_or(-1) > before.unwrap_or(-1) {
                (stalls, wait) = (0, Backoff::new(RETRY_MOST));
            }
            match sent {
                Ok(()) => break true,
                Err(Failed::Again(why)) if stalls + 1 >= STALLS => {
                    say(&format!("run {run}: no progress in {STALLS} tries ({why}); left for the next backfill"));
                    break false;
                }
                Err(Failed::Again(why)) => {
                    stalls += 1;
                    say(&format!("run {run}: {why}; trying again"));
                    wait.wait().await;
                }
                Err(Failed::Behind(why) | Failed::Refused(why)) => {
                    say(&format!("run {run}: not sent: {why}"));
                    break false;
                }
            }
        };
        if !sent {
            done.failed += 1;
            continue;
        }
        let gz = logs.join(format!("run-{run}.log.gz"));
        let mut tries = 0;
        let attached = loop {
            if let Err(e) = gzip_log(logs, run, &masker, &gz) {
                say(&format!("run {run}: gzipping its log: {e}"));
                break false;
            }
            match core.attach(&ws, run, &gz).await {
                Ok(()) => break true,
                Err(Failed::Again(why)) if tries < 5 => {
                    tries += 1;
                    say(&format!("run {run}: its log: {why}; trying again"));
                    wait.wait().await;
                }
                Err(Failed::Again(why) | Failed::Behind(why) | Failed::Refused(why)) => {
                    say(&format!("run {run}: its log isn't attached: {why}"));
                    break false;
                }
            }
        };
        let _ = std::fs::remove_file(&gz);
        if !attached {
            done.failed += 1;
            continue;
        }
        note_done(logs, run);
        done.runs += 1;
        done.events += events;
        say(&format!("run {run}: {events} events and its log"));
        tokio::time::sleep(pause).await;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Masker {
        Masker::default()
    }

    /// The Trace extension's own masker cases (pointman-trace 0.5.0's tests/test_runs.py), so retiring it hides no
    /// less: each secret is gone, and each ordinary text stays as it was. Core's re-mask reads the same file.
    /// MB-1206: a text is shown as it's written, cut off anywhere, and nothing of a secret in it is, wherever the cut
    /// falls. More of it only ever adds to what was shown.
    #[test]
    fn a_text_cut_off_anywhere_shows_nothing_of_its_secrets() {
        let mut m = Masker::default();
        // one with spaces, one that starts inside it, one that starts as it ends, one over lines
        let given = ["correct horse battery staple", "horse battery nail", "staple and é glue", "first line\nsecond line"];
        m.add(given.map(Hashed::of));
        let key = "-----BEGIN RSA PRIVATE KEY-----\nMIIEow one two\nthree four==\n-----END RSA PRIVATE KEY-----";
        let secrets = [given[0], given[1], given[2], given[3], key, "sk-ant-REDACTED", "tr0ub4dor&3",
                       "my long pass phrase", "Zm9vYmFyOmJheg==", "hunter2hunter2"];
        let pieces: Vec<&str> = secrets.iter().flat_map(|s| s.split_whitespace()).filter(|w| w.len() > 3).collect();
        for s in secrets {
            let said = match s {
                "tr0ub4dor&3" => format!("set DB_PASSWORD = {s}"),
                "my long pass phrase" => format!("env [\"API_TOKEN\", \"{s}\"]"),
                "Zm9vYmFyOmJheg==" => format!("Authorization: Basic {s}"),
                "hunter2hunter2" => format!("https://me:{s}@example.com/x"),
                _ => s.to_string(),
            };
            let text = format!("Here it is: {said} and on it goes, coral reef.\nThen {said}, more, and more of the same words. ");
            let whole = m.mask(&text);
            assert_eq!(whole.matches(SECRET).count(), 2, "{whole}");
            let mut last = String::new();
            for i in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
                let shown = m.mask_unfinished(&text[..i]);
                let bare = shown.replace("Authorization: Basic", "");
                assert!(!pieces.iter().any(|p| bare.contains(p)), "{s:?} cut at {i}: {shown:?}");
                assert!(whole.starts_with(&shown), "{s:?} cut at {i}: {shown:?}");
                assert!(shown.len() >= last.len(), "{s:?} cut at {i}: {last:?} then {shown:?}");
                last = shown;
            }
            assert_eq!(last, whole);
        }
        // glued to what's before it, and the last thing written
        for (s, i) in given.iter().flat_map(|s| (1..s.len()).map(move |i| (s, i))).filter(|(s, i)| s.is_char_boundary(*i)) {
            let shown = m.mask_unfinished(&format!("so x{}", &s[..i]));
            assert!(["so ", "so x"].contains(&shown.as_str()), "{s:?} cut at {i}: {shown:?}");
        }
    }

    #[test]
    fn hides_what_the_trace_extension_hid() {
        let cases: Value = serde_json::from_str(include_str!("../../tests/fixtures/traces/masker.json")).unwrap();
        let mut leaked = vec![];
        for case in cases["hidden"].as_array().unwrap() {
            let (raw, secret) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
            let out = m().mask(raw);
            if out.contains(secret) {
                leaked.push(format!("{raw:?} -> {out:?}"));
            }
        }
        let mut changed = vec![];
        for s in cases["kept"].as_array().unwrap() {
            let (s, out) = (s.as_str().unwrap(), m().mask(s.as_str().unwrap()));
            if out != s {
                changed.push(format!("{s:?} -> {out:?}"));
            }
        }
        assert!(leaked.is_empty() && changed.is_empty(), "leaked:\n{}\nchanged:\n{}", leaked.join("\n"), changed.join("\n"));
    }

    #[test]
    fn secret_names_are_words_of_them() {
        for yes in
            ["GH_TOKEN", "OPENAI_API_KEY", "AWS_SECRET_ACCESS_KEY", "DB_PASSWORD", "apiKey", "accessToken", "PASS"]
        {
            assert!(secret_name(yes), "{yes}");
        }
        for no in ["key", "PATH", "max_tokens", "input_tokens", "KEYCHAIN_PATH", "passed", "monkey", "SSH_AUTH_SOCK"] {
            assert!(!secret_name(no), "{no}");
        }
    }

    #[test]
    fn a_runs_given_secrets_are_hidden_by_their_hashes() {
        let mut masker = m();
        let env = [("LINEAR_API_KEY", "lin_api_9f8e7d6c5b4a"), ("HOME", "/Users/x"), ("MB_TOKEN", "short")];
        masker.add(Masker::of_env(env));
        assert_eq!(masker.given.len(), 1, "a short value and a path aren't secrets");
        assert_eq!(
            masker.mask("curl -H 'x: lin_api_9f8e7d6c5b4a' https://x"),
            format!("curl -H 'x: {SECRET}' https://x")
        );
        assert_eq!(masker.mask("lin_api_9f8e7d6c5b4aZ"), format!("{SECRET}Z"));
        // never the value itself: only its hash and first bytes
        let kept = serde_json::to_string(&masker.given[0]).unwrap();
        assert!(!kept.contains("9f8e7d6c5b4a"), "{kept}");
    }

    #[cfg(unix)]
    #[test]
    fn a_secret_given_through_the_masks_file_is_hidden() {
        let dir = std::env::temp_dir().join(format!("tn-masks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        note_given(&dir, 7, &[Hashed::of("hunter2-but-longer")]).unwrap();
        let mut masker = m();
        masker.add(read_given(&dir, 7));
        assert_eq!(masker.mask("pw is hunter2-but-longer."), format!("pw is {SECRET}."));
        let mode = std::fs::metadata(masks_file(&dir, 7)).unwrap().permissions();
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn known_key_shapes_are_hidden() {
        let cases = [
            "sk-ant-oat01-abcdefghijklmnop",
            "sk-proj-abcdefghijklmnop",
            "ghp_abcdefghijklmnopqrstuvwxyz0123",
            "gho_abcdefghijklmnopqrstuvwxyz0123",
            "github_pat_11ABCDEFG0123456789_abcdefghij",
            "ss_live_abcdefghijklmnop",
            "glsa_abcdefghijklmnopqrstuvwx_12345678",
            "glc_abcdefghijklmnopqrstuvwxyz==",
            "xoxb-123456789012-abcdefghijkl",
            "xoxp-123456789012-abcdefghijkl",
            "AKIAIOSFODNN7EXAMPLE",
            "sk_live_abcdefgh12345678",
            "whsec_abcdefgh12345678",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        ];
        for key in cases {
            let out = m().mask(&format!("the key is {key} ok"));
            assert_eq!(out, format!("the key is {SECRET} ok"), "{key}");
        }
    }

    #[test]
    fn a_pem_private_key_is_hidden_whole() {
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk\nAAAA\n-----END OPENSSH PRIVATE KEY-----";
        assert_eq!(m().mask(&format!("x\n{pem}\ny")), format!("x\n{SECRET}\ny"));
        assert_eq!(m().mask("-----BEGIN RSA PRIVATE KEY-----\nMIIE cut off"), SECRET);
        assert_eq!(m().mask("-----BEGIN PUBLIC KEY-----"), "-----BEGIN PUBLIC KEY-----", "a public key stays");
    }

    #[test]
    fn named_values_userinfo_and_auth_schemes_are_hidden() {
        assert_eq!(m().mask("export GH_TOKEN=abc123def"), format!("export GH_TOKEN={SECRET}"));
        assert_eq!(m().mask(r#"{"api_key": "abc123def"}"#), format!(r#"{{"api_key": "{SECRET}"}}"#));
        assert_eq!(m().mask(r#"["DB_PASSWORD", "hunter22"]"#), format!(r#"["DB_PASSWORD", "{SECRET}"]"#));
        assert_eq!(
            m().mask("git clone https://me:pw123@github.com/x"),
            format!("git clone https://{SECRET}@github.com/x")
        );
        assert_eq!(m().mask("Authorization: Bearer abc.def.ghi123"), format!("Authorization: Bearer {SECRET}"));
        // what only looks like one stays
        for keep in ["max_tokens: 1000", "tests passed=12", r#"key = "cmd+k""#, "token_count: 5", "password: true"] {
            assert_eq!(m().mask(keep), keep);
        }
    }

    #[test]
    fn bearer_and_basic_hide_credentials_not_words() {
        for keep in
            ["a basic implementation", "Bearer tokens", "the bearer of bad news arrived", "ssh://git@host/x.git"]
        {
            assert_eq!(m().mask(keep), keep);
        }
        assert_eq!(m().mask("Basic dXNlcjpwYXNz"), format!("Basic {SECRET}"));
        assert_eq!(m().mask("curl -H 'Bearer abc.def.ghi'"), format!("curl -H 'Bearer {SECRET}'"));
        assert_eq!(m().mask("Authorization: Bearer lowercaseonly"), format!("Authorization: Bearer {SECRET}"));
        assert_eq!(m().mask("https://ghtoken-0123456789abcdef@x.io"), format!("https://{SECRET}@x.io"));
    }

    #[test]
    fn a_tool_calls_input_reads_the_same_in_its_event_and_the_log() {
        let mut masker = m();
        masker.add([Hashed::of(r#"pa"ss\wo"rd-123"#)]);
        let input = json!({"api_key": "abcd1234efgh", "command": r#"login --pw 'pa"ss\wo"rd-123'"#});
        let line = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "t1", "name": "Bash", "input": input}]}})
        .to_string();
        let event = &Mapper::new(1, 0, None, HashMap::new()).line(&line, &masker)[0];
        let logged: Value = serde_json::from_str(&masker.mask_line(&line)).unwrap();
        let logged = &logged["message"]["content"][0]["input"];
        assert_eq!(logged, &json!({"api_key": SECRET, "command": format!("login --pw '{SECRET}'")}));
        assert_eq!(event.text.as_deref(), Some(logged.to_string().as_str()));
    }

    #[test]
    fn a_secret_files_values_are_its_values() {
        let env = "# made by the vault\nexport GH_TOKEN=\"ghp_x1y2z3w4\"\nshort=abc\nDB_URL=postgres://u:p@h/db\n-----BEGIN KEY-----";
        assert_eq!(file_values(env), ["ghp_x1y2z3w4", "postgres://u:p@h/db", "-----BEGIN KEY-----"]);
    }

    #[test]
    fn opaque_keys_are_hidden_and_shas_and_uuids_stay() {
        let sha = "94af888e1fe24a0661b43458e18d7ae8b63b39a9";
        assert_eq!(m().mask(&format!("commit {sha}")), format!("commit {sha}"));
        let uuid = "ff936979-818c-5476-bfd2-f48aa5eba2ee";
        assert_eq!(m().mask(&format!("session {uuid}")), format!("session {uuid}"));
        assert_eq!(m().mask("key Xq7Rt2LmZ9vB4nK8pW3sYd6Hj1Fg5CaE0uTo"), format!("key {SECRET}"));
        assert_eq!(m().mask("ALLCAPSWORDSANDDIGITS0123456789ABCDEF"), "ALLCAPSWORDSANDDIGITS0123456789ABCDEF");
        // behind an underscore too, at the start, and with what's before it kept
        assert_eq!(m().mask("MY_KEY_Xq7Rt2LmZ9vB4nK8pW3sYd6Hj1Fg5CaE0uTo"), format!("MY_KEY_{SECRET}"));
        assert_eq!(m().mask("Xq7Rt2LmZ9vB4nK8pW3sYd6Hj1Fg5CaE0uTo!"), format!("{SECRET}!"));
        // hex digests stay: a 40-hex git SHA and a 64-hex sha256, bare and after an underscore
        let sha256 = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        for keep in [sha.to_string(), sha256.to_string(), format!("blob_{sha256}"), format!("rev_{sha}")] {
            assert_eq!(m().mask(&keep), keep);
        }
        let name = "a_runs_events_reach_core_in_order_and_masked_then_its_log_attached_and_its_marker_removed";
        assert_eq!(m().mask(name), name, "a long snake_case name");
    }

    /// The prefixed keys shipwright found unmasked ([23556]), each made up: bare, in JSON, and after a constant whose
    /// name alone isn't a secret's.
    #[test]
    fn prefixed_keys_are_hidden_where_they_appear() {
        let keys = [
            "lin_api_Ab3dEf6hIj9kLm2nOp5qRs8tUv1wXy4zAb7dEf0h",
            "hf_aBcDeFgHiJkLmNoPqRsTuVwXyZ012345",
            "npm_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789",
            "sk_0123456789abcdef0123456789abcdef0123456789abcdef",
            "AIzaSyA1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q",
            "glpat-aBcDeFgHiJkLmNoPqRsT",
        ];
        for key in keys {
            assert_eq!(m().mask(&format!("the key is {key}.")), format!("the key is {SECRET}."), "{key}");
            assert_eq!(m().mask(&format!(r#"{{"id": "{key}"}}"#)), format!(r#"{{"id": "{SECRET}"}}"#), "{key}");
            assert_eq!(
                m().mask(&format!(r#"const KEY: &str = "{key}";"#)),
                format!(r#"const KEY: &str = "{SECRET}";"#)
            );
        }
    }

    #[test]
    fn a_log_line_is_masked_and_stays_json() {
        let line = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"GH_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123"},{"type":"image","source":{"type":"base64","data":"Xq7Rt2LmZ9vB4nK8pW3sYd6Hj1Fg5CaE0uTo"}}]}}"#;
        let out: Value = serde_json::from_str(&m().mask_line(line)).unwrap();
        assert_eq!(out["message"]["content"][0]["content"], format!("GH_TOKEN={SECRET}"));
        assert_eq!(
            out["message"]["content"][1]["source"]["data"], "Xq7Rt2LmZ9vB4nK8pW3sYd6Hj1Fg5CaE0uTo",
            "an image stays"
        );
    }

    fn kinds(events: &[pb::RunEvent]) -> Vec<Kind> {
        events.iter().map(|e| e.kind.as_known().unwrap()).collect()
    }

    /// Lines as Claude Code 2.1.310 writes them with `--replay-user-messages` (mac-m4, 27 Oct), shortened.
    const RUN: &[&str] = &[
        r#"{"type":"system","subtype":"hook_started","hook_name":"SessionStart:startup","session_id":"s1","uuid":"u0"}"#,
        r#"{"type":"system","subtype":"init","cwd":"/x","model":"claude-opus-5-5","tools":["Bash","Read"],"session_id":"s1"}"#,
        r#"{"type":"user","message":{"role":"user","content":"Relight the loft. GH_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123"},"session_id":"s1","parent_tool_use_id":null,"timestamp":"2026-10-27T10:00:00.000Z","isReplay":true}"#,
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":50,"session_id":"s1"}"#,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_1","content":[{"type":"thinking","thinking":"","signature":"abc"}],"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":7}},"parent_tool_use_id":null,"session_id":"s1","timestamp":"2026-10-27T10:00:01.000Z","request_id":"req_1"}"#,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_1","content":[{"type":"thinking","thinking":"Read the notes first."}],"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":7}},"parent_tool_use_id":null,"session_id":"s1","timestamp":"2026-10-27T10:00:01.000Z","request_id":"req_1"}"#,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_1","content":[{"type":"text","text":"On it."}],"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":7}},"parent_tool_use_id":null,"session_id":"s1","timestamp":"2026-10-27T10:00:01.500Z","request_id":"req_1"}"#,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_1","content":[{"type":"tool_use","id":"toolu_1","name":"Task","input":{"prompt":"look"}}],"usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":7}},"parent_tool_use_id":null,"session_id":"s1","timestamp":"2026-10-27T10:00:02.000Z","request_id":"req_1"}"#,
        r#"{"type":"assistant","message":{"model":"claude-haiku-5-5","id":"msg_2","content":[{"type":"tool_use","id":"toolu_2","name":"Read","input":{"file_path":"/x/notes.md"}}],"usage":{"input_tokens":3,"output_tokens":4}},"parent_tool_use_id":"toolu_1","session_id":"s1","timestamp":"2026-10-27T10:00:03.000Z"}"#,
        r#"{"type":"tool_progress","tool_use_id":"toolu_2","tool_name":"Read","session_id":"s1"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_2","type":"tool_result","content":"no such file","is_error":true}]},"parent_tool_use_id":"toolu_1","session_id":"s1","timestamp":"2026-10-27T10:00:03.250Z"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_1","type":"tool_result","content":[{"type":"text","text":"nothing there"}]}]},"parent_tool_use_id":null,"session_id":"s1","timestamp":"2026-10-27T10:00:05.000Z"}"#,
        r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","utilization":0.85},"session_id":"s1"}"#,
        r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":6000,"result":"Done.","total_cost_usd":0.25,"usage":{"input_tokens":10,"cache_creation_input_tokens":200,"cache_read_input_tokens":9000,"output_tokens":40},"session_id":"s1"}"#,
        r#"{"type":"user","message":{"role":"user","content":"Also the sky."},"session_id":"s1","parent_tool_use_id":null,"timestamp":"2026-10-27T10:01:00.000Z","isReplay":true}"#,
        r#"{"type":"assistant","message":{"model":"claude-opus-5-5","id":"msg_3","content":[{"type":"text","text":"Sky too."}],"usage":{"input_tokens":1,"output_tokens":3}},"parent_tool_use_id":null,"session_id":"s1","timestamp":"2026-10-27T10:01:02.000Z"}"#,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":3000,"result":"","errors":["API Error: 529"],"total_cost_usd":0.40,"session_id":"s1"}"#,
    ];

    fn mapped(lines: &[&str]) -> Vec<pb::RunEvent> {
        let mut mapper = Mapper::new(5, 1_000, None, HashMap::new());
        lines.iter().flat_map(|l| mapper.line(l, &m())).collect()
    }

    #[test]
    fn a_runs_lines_are_its_events_in_order() {
        let events = mapped(RUN);
        use Kind::*;
        assert_eq!(
            kinds(&events),
            [
                KIND_SYSTEM,
                KIND_SYSTEM,
                KIND_PROMPT,
                KIND_THINKING,
                KIND_TEXT,
                KIND_TOOL_CALL,
                KIND_TOOL_CALL,
                KIND_TOOL_RESULT,
                KIND_TOOL_RESULT,
                KIND_SYSTEM,
                KIND_TURN_END,
                KIND_PROMPT,
                KIND_TEXT,
                KIND_TURN_END
            ]
        );
        assert!(events.iter().enumerate().all(|(i, e)| e.seq == i as i64), "seq from 0 with no gaps");
        assert!(events.iter().all(|e| e.run.id == "run_5"));
        // the prompt, masked
        assert_eq!(events[2].text.as_deref(), Some(format!("Relight the loft. GH_TOKEN={SECRET}").as_str()));
        assert_eq!(events[2].at.seconds, 1_793_095_200);
        // the first lines have no time of their own: the run's start
        assert_eq!((events[0].at.seconds, events[0].at.nanos), (1, 0));
    }

    #[test]
    fn model_calls_carry_their_usage_and_request() {
        let events = mapped(RUN);
        let (thinking, call) = (&events[3], &events[5]);
        assert_eq!(thinking.text.as_deref(), Some("Read the notes first."));
        for e in [thinking, call] {
            assert_eq!(e.request.as_deref(), Some("req_1"));
            assert_eq!(e.model.as_deref(), Some("claude-opus-5-5"));
            assert_eq!((e.tokens_in, e.tokens_out, e.tokens_cached), (Some(102), Some(7), Some(5000)));
        }
        // no request id: its message's id
        assert_eq!(events[6].request.as_deref(), Some("msg_2"));
    }

    #[test]
    fn tool_calls_pair_with_their_results() {
        let events = mapped(RUN);
        let (task, read) = (&events[5], &events[6]);
        assert_eq!((task.tool.as_deref(), task.call.as_deref()), (Some("Task"), Some("toolu_1")));
        assert_eq!(task.text.as_deref(), Some(r#"{"prompt":"look"}"#));
        assert_eq!(read.parent_call.as_deref(), Some("toolu_1"), "a sub-agent's call is under the Task that began it");
        let (failed, done) = (&events[7], &events[8]);
        assert_eq!((failed.call.as_deref(), failed.tool.as_deref()), (Some("toolu_2"), Some("Read")));
        assert!(failed.error);
        assert_eq!(failed.ms, Some(250));
        assert_eq!(failed.parent_call.as_deref(), Some("toolu_1"));
        assert_eq!((done.text.as_deref(), done.ms, done.error), (Some("nothing there"), Some(3000), false));
    }

    #[test]
    fn a_turns_end_has_its_tokens_and_what_it_cost() {
        let events = mapped(RUN);
        let (first, second) = (&events[10], &events[13]);
        // a new session (SessionStart:startup): all of its first total is its first turn's
        assert_eq!(first.cost_usd, Some(0.25));
        assert_eq!((first.tokens_in, first.tokens_out, first.tokens_cached), (Some(210), Some(40), Some(9000)));
        assert_eq!(first.ms, Some(6000));
        assert_eq!(first.at.seconds, 1_793_095_206, "its prompt and its time");
        assert!(!first.error && first.text.is_none());
        assert_eq!(second.cost_usd, Some(0.15), "the change in the session's total");
        assert!(second.error);
        assert_eq!(second.text.as_deref(), Some("API Error: 529"));
    }

    #[test]
    fn a_resumed_sessions_cost_is_from_its_total_before() {
        let result =
            r#"{"type":"result","subtype":"success","is_error":false,"total_cost_usd":20.5,"session_id":"s9"}"#;
        let known = Mapper::new(1, 0, Some(20.0), HashMap::new()).line(result, &m());
        assert_eq!(known[0].cost_usd, Some(0.5));
        let unknown = Mapper::new(1, 0, None, HashMap::new()).line(result, &m());
        assert_eq!(unknown[0].cost_usd, None, "a resumed session whose total before isn't known");
        let totals = HashMap::from([("s9".to_string(), 19.0)]);
        let mut backfilled = Mapper::new(1, 0, None, totals);
        assert_eq!(
            backfilled.line(result, &m())[0].cost_usd,
            Some(1.5),
            "the session's total as the run before left it"
        );
        assert_eq!(backfilled.session_total(), Some(("s9".into(), 20.5)));
    }

    #[test]
    fn rate_limits_and_hooks_are_system_notes() {
        let events = mapped(RUN);
        assert!(events[0].text.as_deref().unwrap().contains("SessionStart:startup"));
        let init: Value = serde_json::from_str(events[1].text.as_deref().unwrap()).unwrap();
        assert_eq!(init, json!({"subtype": "init", "cwd": "/x", "model": "claude-opus-5-5", "tools": 2}));
        assert!(events[9].text.as_deref().unwrap().contains("allowed_warning"));
        let rejected = Mapper::new(1, 0, None, HashMap::new())
            .line(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#, &m());
        assert!(rejected[0].error);
    }

    #[test]
    fn long_words_are_cut_and_say_so() {
        let long = "y".repeat(MAX_TEXT + 10);
        let line = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": long}]}}).to_string();
        let e = &Mapper::new(1, 0, None, HashMap::new()).line(&line, &m())[0];
        assert_eq!(e.text.as_ref().unwrap().chars().count(), MAX_TEXT);
        assert!(e.cut);
    }

    #[test]
    fn a_runs_parts_are_one_run_oldest_first() {
        let dir = std::env::temp_dir().join(format!("tn-parts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(dir.join(name), text).unwrap();
            std::thread::sleep(Duration::from_millis(20)); // each written after the one before
        };
        write("run-9-stuck.json", "a\n");
        write("run-9-1.json", "b\n");
        write("run-9-restarted.json", "c");
        write("run-9.json", "d\n");
        write("run-90.json", "not this run's\n");
        write("run-9-1.json.bak", "nor this\n");
        let names: Vec<String> =
            parts(&dir, 9, None).iter().map(|p| p.file_name().unwrap().to_string_lossy().into()).collect();
        assert_eq!(names, ["run-9-stuck.json", "run-9-1.json", "run-9-restarted.json", "run-9.json"]);
        let mut r = Reader::new(&dir, 9);
        assert_eq!(r.lines(false), ["a", "b", "c", "d"]);
        // the part going on grows; then it's renamed and a new part begins
        std::fs::OpenOptions::new().append(true).open(dir.join("run-9.json")).unwrap().write_all(b"e\nf").unwrap();
        assert_eq!(r.lines(false), ["e"], "half a line waits");
        std::fs::rename(dir.join("run-9.json"), dir.join("run-9-2.json")).unwrap();
        std::fs::write(dir.join("run-9.json"), "g\n").unwrap();
        assert_eq!(r.lines(false), ["f", "g"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_batch_is_the_first_event_alone_until_core_says_its_last() {
        let mut mapper = Mapper::new(5, 0, None, HashMap::new());
        let mut out = Outbox::default();
        for i in 0..250 {
            out.push(
                mapper.line(
                    &json!({"type": "assistant", "message": {"content": [{"type": "text", "text": format!("t{i}")}]}})
                        .to_string(),
                    &m(),
                ),
            );
        }
        assert_eq!(out.batch().len(), 1);
        out.acked = Some(0);
        out.drop_acked();
        assert_eq!(out.batch().len(), BATCH);
        assert_eq!(out.batch()[0].seq, 1);
        // big events: fewer, within the bytes a frame takes
        let mut big = Outbox { acked: Some(-1), ..Default::default() };
        let mut mapper = Mapper::new(5, 0, None, HashMap::new());
        for _ in 0..100 {
            big.push(mapper.line(&json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "z".repeat(16000)}]}}).to_string(), &m()));
        }
        let n = big.batch().len();
        assert!(n > 1 && n < 40, "{n}");
    }

    #[test]
    fn new_events_wait_2_s_for_more_from_the_first_of_them() {
        let mut mapper = Mapper::new(5, 0, None, HashMap::new());
        let mut said = |t: &str| {
            let line = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}});
            mapper.line(&line.to_string(), &m())
        };
        let mut first = Outbox::default();
        first.push(said("a"));
        assert!(first.due(false), "the run's first event goes at once: core's answer says its last");

        let mut out = Outbox { acked: Some(0), ..Default::default() };
        assert!(!out.due(false), "nothing waiting");
        out.push(said("b"));
        let t0 = out.waiting.expect("waiting from now");
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert!(!out.due_at(false, at(250)) && !out.due_at(false, at(1999)), "a lone event waits for more");
        out.push(said("c"));
        assert_eq!(out.waiting, Some(t0), "from the first of them");
        assert!(out.due_at(false, at(2000)), "then they go together");
        assert!(out.due_at(true, at(0)), "all of it at the run's end");
        out.acked = Some(2);
        out.drop_acked();
        assert!(out.pending.is_empty() && out.waiting.is_none(), "all in core");
        out.push(said("d"));
        assert!(out.waiting.is_some(), "the next waits from its own");
    }

    /// Core as a test hears it: each append's seqs, and what it said the run was doing.
    #[derive(Default)]
    struct Heard(Mutex<Vec<(Vec<i64>, Option<(String, u64)>)>>);

    impl TraceCore for Heard {
        fn append<'a>(
            &'a self,
            _: &'a str,
            _: i64,
            events: Vec<pb::RunEvent>,
            doing: Option<(String, u64)>,
        ) -> Fut<'a, Result<i64, Failed>> {
            Box::pin(async move {
                let seqs: Vec<i64> = events.iter().map(|e| e.seq).collect();
                let last = seqs.last().copied().unwrap_or(-1);
                self.0.lock().unwrap().push((seqs, doing));
                Ok(last)
            })
        }
        fn attach<'a>(&'a self, _: &'a str, _: i64, _: &'a Path) -> Fut<'a, Result<(), Failed>> {
            Box::pin(async { Ok(()) })
        }
        fn workspace(&self) -> Fut<'_, Result<String, Failed>> {
            Box::pin(async { Ok("ws_1".into()) })
        }
    }

    #[tokio::test]
    async fn what_a_run_is_doing_goes_with_its_events_once_it_changed() {
        let core = Heard::default();
        let mut mapper = Mapper::new(5, 0, None, HashMap::new());
        let mut said = |t: &str| {
            let line = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": t}]}});
            mapper.line(&line.to_string(), &m())
        };
        let reading = |steps: u64| Some(("Reading wake.py".to_string(), steps));
        let mut out = Outbox { acked: Some(-1), ..Default::default() };
        out.push(said("a"));
        out.send(&core, "ws_1", 5, true).await.unwrap();
        out.doing = reading(1);
        out.push(said("b"));
        out.send(&core, "ws_1", 5, true).await.unwrap();
        out.push(said("c"));
        out.send(&core, "ws_1", 5, true).await.unwrap();
        out.doing = reading(2);
        out.push(said("d"));
        out.send(&core, "ws_1", 5, true).await.unwrap();
        assert_eq!(
            *core.0.lock().unwrap(),
            [(vec![0], None), (vec![1], reading(1)), (vec![2], None), (vec![3], reading(2))],
            "nothing said yet, then each change once"
        );
    }

    /// `agent.run` (EXT-198): a run's start at once, a change within TELL_EVERY held back until it's past, then its
    /// newest; the same never said twice.
    #[test]
    fn extensions_hear_a_runs_start_at_once_and_its_changes_15_s_apart() {
        let t0 = Instant::now();
        let mut told = Told { run: Default::default(), now: Default::default(), heard: None, at: None };
        let mut due = |now: Duration, doing: (&str, u64)| {
            told.now = (doing.0.to_string(), doing.1);
            told.due(t0 + now).map(|m| (m.activity, m.steps))
        };
        assert_eq!(due(Duration::ZERO, ("", 0)), Some(("".into(), 0)), "its start");
        assert_eq!(due(Duration::from_secs(1), ("", 0)), None, "nothing new");
        assert_eq!(due(Duration::from_secs(5), ("Reading wake.py", 2)), None, "within 15 s: held");
        assert_eq!(due(TELL_EVERY, ("Editing wake.py", 3)), Some(("Editing wake.py".into(), 3)), "the newest at 15 s");
        assert_eq!(due(TELL_EVERY * 3, ("Editing wake.py", 3)), None, "said already");
    }

    /// A run's end is told once, with what it was last doing, however often it's said to end; a run of no agent's
    /// (`who` None) is never told.
    #[test]
    fn extensions_hear_a_runs_end_once_and_of_a_run_of_no_agent_nothing() {
        let traces = Traces::new(std::env::temp_dir().join(format!("mbn-told-{}", std::process::id())));
        let heard = Arc::new(Mutex::new(vec![]));
        let h = heard.clone();
        traces.set_tell(Tell {
            who: Box::new(|run| {
                (run == 1).then(|| wire::AgentRunRequest { run: wire::run_id(run).into(), ..Default::default() })
            }),
            send: Box::new(move |m| h.lock().unwrap().push(wire::to_json(m))),
        });
        for run in [1, 2] {
            traces.tell(run, None, false);
            traces.tell(run, Some(("Reading wake.py".into(), 2)), false);
            traces.tell(run, None, true);
            traces.tell(run, None, true);
            traces.ended(run);
        }
        assert_eq!(
            *heard.lock().unwrap(),
            [
                json!({"run": {"id": "run_1"}, "state": "STATE_WORKING"}),
                json!({"run": {"id": "run_1"}, "state": "STATE_ENDED", "activity": "Reading wake.py", "steps": 2}),
            ]
        );
        assert!(traces.told.lock().unwrap().is_empty(), "no run stays told once it's ended");
    }

    #[test]
    fn a_runs_activity_goes_masked_and_300_characters_at_most() {
        let mut seen = Seen::new(&crate::claude::Claude);
        seen.activity = Some(format!("Pushing with ghp_abcdefghijklmnopqrstuvwxyz0123 {}", "x".repeat(400)));
        let text = doing_text(&seen, &m());
        assert!(text.starts_with(&format!("Pushing with {SECRET} x")), "{text}");
        assert_eq!(text.chars().count(), ACTIVITY_MAX);
        assert_eq!(doing_text(&Seen::new(&crate::claude::Claude), &m()), "", "none yet: as runs.rs says it");
    }

    #[test]
    fn a_big_gzipped_log_is_streamed_line_by_line_to_the_same_bytes() {
        // a part several times the reader's buffer, with blank lines and a last line that has no newline
        let dir = std::env::temp_dir().join(format!("tn-gz-big-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut lines = vec![];
        for i in 0..20_000 {
            let pad = "x".repeat(i % 300);
            lines.push(if i % 97 == 0 { "   ".to_string() } else { format!("{{\"n\":{i},\"pad\":\"{pad}\"}}") });
        }
        let mut body = lines.join("\n");
        body.push('\n');
        body.push_str("last line, no newline");
        std::fs::write(dir.join("run-4.json"), &body).unwrap();
        let out = dir.join("out.gz");
        gzip_log(&dir, 4, &m(), &out).unwrap();
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&out).unwrap()).read_to_string(&mut text).unwrap();
        let expected: String = lines
            .iter()
            .map(String::as_str)
            .chain(["last line, no newline"])
            .filter(|l| !l.chars().all(char::is_whitespace))
            .map(|l| format!("{}\n", m().mask_line(l)))
            .collect();
        assert!(text.len() > 1 << 20, "the test should cover more than the buffer");
        assert!(text == expected, "streamed output differs from the line-by-line expectation");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_gzipped_log_is_masked_and_the_same_each_time() {
        let dir = std::env::temp_dir().join(format!("tn-gz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("run-3-1.json"), format!("{}\n", RUN[2])).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(dir.join("run-3.json"), format!("{}\n{}", RUN[6], RUN[13])).unwrap();
        let (a, b) = (dir.join("a.gz"), dir.join("b.gz"));
        gzip_log(&dir, 3, &m(), &a).unwrap();
        gzip_log(&dir, 3, &m(), &b).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&a).unwrap()).read_to_string(&mut text).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "both parts, the earlier first");
        assert!(lines[0].contains(SECRET) && !text.contains("ghp_"), "{}", lines[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
