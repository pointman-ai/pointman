//! Permission rules in this machine's `~/.claude/settings.json` (MB-335, docs/dev/permissions.md; James,
//! thread 4841 [5103]/[5113]): an agent asks for a rule, a person approves it in the app, and the node
//! writes it. Every Claude Code session of this user here then has it, `autoMode` rules included, which
//! Claude Code reads only from this file.
//!
//! Adding needs a signature: the app's Approve signs `permission.add` with a device key pinned on this
//! machine, core relays it as a job, and the node checks it as it checks a terminal's open (signed.rs),
//! plus that the request is the job's and hasn't been added before. Removing needs none, so it only
//! takes rules out of the lists that allow: taking out a deny or ask rule would loosen things.
//! `permission.list` reads the five lists for the apps (James, [5142]), and nothing else in the file:
//! its `env` can hold secrets.

use std::collections::HashMap;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};
use tracing::{info, warn};

use crate::config;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::signed::{self, Here, Nonces};
use crate::types::pointman::v1::{
    MachineRef, PermissionAddParams, PermissionAddResult, PermissionRef, PermissionListParams, PermissionListResult,
};
use crate::wakes::Allow;

/// The job kind: a rule added, signed by a pinned device.
pub const KIND: &str = "permission.add";
/// How long an approval keeps (seconds): core holds one approved while this node was away and sends it once the
/// node is back (James, thread 1018 [13734]), so it may have been signed this long before. The request's record
/// on disk (`Used`) keeps it from being added twice.
pub const QUEUED_FOR: i64 = 24 * 60 * 60;
/// The job kind that reads the lists, for the apps; no signature, as it changes nothing.
pub const LIST_KIND: &str = "permission.list";
/// The only file rules go in, as the signature names it.
pub const FILE: &str = "~/.claude/settings.json";
/// The lists a rule may go in, as `section.key`.
pub const LISTS: [&str; 5] =
    ["permissions.allow", "permissions.ask", "permissions.deny", "autoMode.allow", "autoMode.environment"];
/// The lists a rule comes out of without a signature: the ones that allow, so taking one out tightens.
pub const REMOVABLE: [&str; 3] = ["permissions.allow", "autoMode.allow", "autoMode.environment"];
/// Claude Code's own rules in an `autoMode` list: kept first in every one the node makes, never removed.
pub const DEFAULTS: &str = "$defaults";
/// The longest rule taken (autoMode rules are sentences).
pub const MAX_RULE: usize = 1000;

pub fn is_permission_kind(kind: &str) -> bool {
    kind == KIND || kind == LIST_KIND
}

/// A list as typed: `allow`, `ask` and `deny` are `permissions.`'s; else its full name, one of [`LISTS`].
pub fn full_list(name: &str) -> Result<&'static str, String> {
    let name = name.trim();
    let full = if name.contains('.') { name.to_string() } else { format!("permissions.{name}") };
    LISTS
        .iter()
        .copied()
        .find(|l| *l == full)
        .ok_or_else(|| format!("list {name:?}: allow, ask, deny, autoMode.allow or autoMode.environment"))
}

/// The settings file this user's Claude Code reads.
pub fn settings_file() -> PathBuf {
    config::home().join(".claude/settings.json")
}

/// A list's section and key ("permissions", "allow"), if it's one of [`LISTS`].
pub fn split_list(list: &str) -> Result<(&'static str, &'static str), String> {
    let known =
        LISTS.iter().find(|l| **l == list).ok_or_else(|| format!("list {list:?}: one of {}", LISTS.join(", ")))?;
    let (section, key) = known.split_once('.').expect("every list is section.key");
    Ok((section, key))
}

/// A rule as it's written: one line, trimmed, at most [`MAX_RULE`] characters, never `$defaults`.
pub fn clean_rule(rule: &str) -> Result<String, String> {
    let rule = rule.trim();
    if rule.is_empty() {
        return Err("rule: empty".into());
    }
    if rule.chars().any(char::is_control) {
        return Err("rule: one line, with no control characters".into());
    }
    if rule.chars().count() > MAX_RULE {
        return Err(format!("rule: at most {MAX_RULE} characters"));
    }
    if rule == DEFAULTS {
        return Err(format!("rule: {DEFAULTS} is Claude Code's own, not a rule to add or remove"));
    }
    Ok(rule.to_string())
}

// ------------------------------------------------------------------------------- the settings file

/// The file as a JSON object: empty when there's none yet; an error when it isn't one, so a file
/// Claude Code can't read either is never written over.
pub fn read(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(&text) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(format!("{} isn't a JSON object: fix it by hand first, nothing was changed", path.display())),
    }
}

/// The file written whole: to a new file beside it, then renamed over it (through a symlink, to where it
/// points), keeping its mode; 0600 when it's new. Two-space indents, as Claude Code writes it.
#[cfg(unix)]
pub fn write(path: &Path, settings: &Map<String, Value>) -> Result<(), String> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = real.parent().ok_or_else(|| format!("{} has no folder", real.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    let mode = std::fs::metadata(&real).map(|m| m.permissions().mode() & 0o777).unwrap_or(0o600);
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let mut text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    text.push('\n');
    let wrote = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|_| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)))
        .and_then(|_| std::fs::rename(&tmp, &real));
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("writing {}: {e}", real.display()));
    }
    Ok(())
}

/// Windows: the file keeps its mode, 0600 when new, and owner-only files aren't there yet (MB-361).
#[cfg(windows)]
pub fn write(path: &Path, _settings: &Map<String, Value>) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).to_string())
}

/// The list's rules, if it's there.
fn list_in<'a>(settings: &'a Map<String, Value>, list: &str) -> Result<Option<&'a Vec<Value>>, String> {
    let (section, key) = split_list(list)?;
    match settings.get(section) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(s)) => match s.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(a)) => Ok(Some(a)),
            Some(_) => Err(format!("{list} in the settings isn't a list: nothing was changed")),
        },
        Some(_) => Err(format!("{section} in the settings isn't an object: nothing was changed")),
    }
}

/// `rule` added to `list` in the file at `path`, keeping everything else: true if it's new, false if it
/// was there already (and the file is left as it was).
pub fn add(path: &Path, list: &str, rule: &str) -> Result<bool, String> {
    let rule = clean_rule(rule)?;
    let (section, key) = split_list(list)?;
    let mut settings = read(path)?;
    if list_in(&settings, list)?.is_some_and(|a| a.iter().any(|r| r.as_str() == Some(rule.as_str()))) {
        return Ok(false);
    }
    let s = settings.entry(section).or_insert_with(|| Value::Object(Map::new()));
    let s = s.as_object_mut().expect("checked by list_in");
    let rules = s.entry(key).or_insert_with(|| {
        // a new autoMode list without $defaults would drop Claude Code's own rules
        Value::Array(if section == "autoMode" { vec![json!(DEFAULTS)] } else { vec![] })
    });
    if rules.is_null() {
        *rules = Value::Array(if section == "autoMode" { vec![json!(DEFAULTS)] } else { vec![] });
    }
    rules.as_array_mut().expect("checked by list_in").push(json!(rule));
    write(path, &settings)?;
    Ok(true)
}

/// `rule` taken out of `list`, only one of [`REMOVABLE`]: true if it was there.
pub fn remove(path: &Path, list: &str, rule: &str) -> Result<bool, String> {
    let rule = clean_rule(rule)?;
    split_list(list)?;
    if !REMOVABLE.contains(&list) {
        return Err(format!(
            "taking a rule out of {list} loosens what Claude Code allows, so it needs a person's approval: \
             ask them to change it"
        ));
    }
    let mut settings = read(path)?;
    let Some(have) = list_in(&settings, list)? else { return Ok(false) };
    if !have.iter().any(|r| r.as_str() == Some(rule.as_str())) {
        return Ok(false);
    }
    let (section, key) = split_list(list)?;
    let rules = settings[section][key].as_array_mut().expect("checked by list_in");
    rules.retain(|r| r.as_str() != Some(rule.as_str()));
    write(path, &settings)?;
    Ok(true)
}

/// All five lists, each by its full name (empty when it isn't there): what `permission.list` answers.
pub fn lists(path: &Path) -> Result<Map<String, Value>, String> {
    let settings = read(path)?;
    let mut out = Map::new();
    for list in LISTS {
        out.insert(list.into(), Value::Array(list_in(&settings, list)?.cloned().unwrap_or_default()));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------- the record

/// One line appended to the node's permissions log (owner-only JSON lines): what changed, and who said so.
#[cfg(unix)]
pub fn log(file: &Path, entry: Value) {
    let mut entry = entry;
    entry["at"] =
        json!(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
    let wrote = file
        .parent()
        .map(std::fs::create_dir_all)
        .unwrap_or(Ok(()))
        .and_then(|_| std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(file))
        .and_then(|mut f| writeln!(f, "{entry}"));
    if let Err(e) = wrote {
        warn!("couldn't log a permission change in {}: {e}", file.display());
    }
}

/// Windows: the log is owner-only, which isn't there yet (MB-361), so nothing is logged.
#[cfg(windows)]
pub fn log(file: &Path, _entry: Value) {
    warn!("couldn't log a permission change in {}: {}", file.display(), crate::compat::not_yet("owner-only files"));
}

/// The log beside the node's socket (~/.local/state/message-board/permissions.log).
pub fn log_file(state_dir: &Path) -> PathBuf {
    state_dir.join("permissions.log")
}

/// Requests added before, on disk (owner-only JSON lines: the request, its list and rule): each is added
/// once, ever. Core sends a node's running jobs again after its stream drops, so the same request again,
/// for the same rule, answers that it's in, and writes nothing.
struct Used {
    file: PathBuf,
    seen: HashMap<String, (String, String)>,
}

impl Used {
    fn load(file: PathBuf) -> Used {
        let seen = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| {
                let s = |k: &str| v[k].as_str().map(str::to_string);
                Some((s("request")?, (s("list")?, s("rule")?)))
            })
            .collect();
        Used { file, seen }
    }

    fn get(&self, request: &str) -> Option<&(String, String)> {
        self.seen.get(request)
    }

    #[cfg(unix)]
    fn mark(&mut self, request: &str, list: &str, rule: &str) -> Result<(), String> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.file)
            .and_then(|mut f| {
                writeln!(f, "{}", json!({"request": request, "list": list, "rule": rule}))?;
                f.sync_all()
            })
            .map_err(|e| format!("{}: {e}", self.file.display()))?;
        self.seen.insert(request.to_string(), (list.to_string(), rule.to_string()));
        Ok(())
    }

    /// Windows: the record is owner-only, which isn't there yet (MB-361).
    #[cfg(windows)]
    fn mark(&mut self, _request: &str, _list: &str, _rule: &str) -> Result<(), String> {
        Err(crate::compat::not_yet(&format!("writing {} owner-only", self.file.display())).to_string())
    }
}

// ------------------------------------------------------------------------------- the job

pub struct Options {
    pub allow_file: PathBuf,
    /// This machine's name, as commands name it.
    pub machine: String,
    /// The settings file rules go in (`~/.claude/settings.json`).
    pub settings: PathBuf,
    /// Where the record of requests added and the log go.
    pub state_dir: PathBuf,
    /// Signed requests' nonces, shared with terminals and answers.
    pub nonces: Arc<Nonces>,
    /// The devices that joined the network (joined.rs).
    pub joined: Arc<crate::joined::Joined>,
}

pub struct Permissions {
    opts: Options,
    /// One change at a time, so two jobs never write the file over each other.
    used: Mutex<Used>,
}

impl Permissions {
    pub fn new(opts: Options) -> Arc<Permissions> {
        let used = Used::load(opts.state_dir.join("permissions-added"));
        Arc::new(Permissions { opts, used: Mutex::new(used) })
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let done = match cmd.kind.as_str() {
            LIST_KIND => jobparams::params::<PermissionListParams>(&cmd.params).and_then(|_| self.list(cmd)),
            _ => match jobparams::params::<PermissionAddParams>(&cmd.params) {
                Ok(p) => {
                    // the signature as the device wrote it ({device, payload, signature}), and the devices it may
                    // come from: pinned here, and the signer if it joined
                    let signed = p.signed.as_option().map(jobparams::value);
                    let devices = match (&signed, Allow::load(&self.opts.allow_file)) {
                        (Some(signed), Ok(allow)) => self.opts.joined.devices(signed, &allow).await,
                        (_, Ok(allow)) => allow.devices,
                        _ => vec![],
                    };
                    self.add(cmd, &p, signed.as_ref(), &devices)
                }
                Err(e) => Err(e),
            },
        };
        match done {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(result) },
            Err(why) => {
                warn!("{} refused: {why}", cmd.kind);
                Outcome { status: "failed", message: why, result: None }
            }
        }
    }

    /// `permission.list`: the five lists, and only those.
    fn list(&self, cmd: &Command) -> Result<(String, Value), String> {
        let m = &self.opts.machine;
        if let Some(other) = cmd.machine.as_deref().filter(|x| x != m) {
            return Err(format!("this is for machine {other}; this node is on {m}"));
        }
        let lists = lists(&self.opts.settings)?;
        let n: usize = lists.values().map(|l| l.as_array().map_or(0, Vec::len)).sum();
        let result = PermissionListResult {
            machine: MachineRef { name: m.clone(), ..Default::default() }.into(),
            file: FILE.into(),
            lists: serde_json::from_value(Value::Object(lists)).map_err(|e| format!("the lists: {e}"))?,
            ..Default::default()
        };
        Ok((format!("{n} rules in {FILE} on {m}"), jobparams::value(&result)))
    }

    /// `permission.add`: checked (module docs), then written.
    fn add(
        &self,
        cmd: &Command,
        p: &PermissionAddParams,
        signed: Option<&Value>,
        devices: &[signed::Device],
    ) -> Result<(String, Value), String> {
        let m = &self.opts.machine;
        if let Some(other) = cmd.machine.as_deref().filter(|x| x != m) {
            return Err(format!("this is for machine {other}; this node is on {m}"));
        }
        let request = &p.request.id;
        let result = |request: &str, rule: &str, list: &str| PermissionAddResult {
            request: PermissionRef { id: request.into(), ..Default::default() }.into(),
            rule: rule.into(),
            list: list.into(),
            file: FILE.into(),
            ..Default::default()
        };
        // the same job again (core sends running ones again after a reconnect): it's in, nothing to write
        if let Some((list, rule)) = self.used.lock().unwrap().get(request) {
            if (list.as_str(), rule.as_str()) != (p.list.as_str(), p.rule.as_str()) {
                return Err(format!("request {request} was added here before, for another rule"));
            }
            let message = format!("`{rule}` is in {list} in {FILE} on {m}: request {request} was added before");
            let again = PermissionAddResult { added: Some(false), again: Some(true), ..result(request, rule, list) };
            return Ok((message, jobparams::value(&again)));
        }
        let allow = Allow::load(&self.opts.allow_file)?;
        if allow.permission_grants == Some(false) {
            return Err(format!(
                "{m} takes no permission rules from the apps (node-allow.toml: permission_grants = false)"
            ));
        }
        let signed =
            signed.ok_or_else(|| format!("adding a permission rule has to be signed by a device {m} trusts"))?;
        let here = Here { machine: m, workspace: allow.workspace.as_deref(), devices };
        let v = signed::verify_queued(signed, KIND, &here, &self.opts.nonces, QUEUED_FOR)?;
        // what was signed is the job's params, as today's JSON has them
        let today = jobparams::value(p);
        let field = |k: &str| today.get(k).cloned().unwrap_or(Value::Null);
        v.matches(&[
            ("request", field("request")),
            ("rule", field("rule")),
            ("list", field("list")),
            ("file", field("file")),
        ])?;
        let request = Some(request.as_str()).filter(|r| !r.is_empty()).ok_or("the job names no request")?.to_string();
        if p.file != FILE {
            return Err(format!("rules go only in {FILE} here"));
        }
        let list = p.list.clone();
        split_list(&list)?;
        let rule = clean_rule(&p.rule)?;
        let mut used = self.used.lock().unwrap();
        if used.get(&request).is_some() {
            return Err(format!("request {request} was added here before"));
        }
        let added = add(&self.opts.settings, &list, &rule)?;
        used.mark(&request, &list, &rule)?;
        drop(used);
        let by = &v.device;
        log(
            &log_file(&self.opts.state_dir),
            json!({"op": KIND, "request": request, "rule": rule, "list": list, "added": added,
                   "device": by.fingerprint, "handle": field("handle"), "channel": field("channel")}),
        );
        info!(
            "{rule} {} {list} in {FILE}, approved by {} ({})",
            if added { "added to" } else { "already in" },
            by.name,
            by.fingerprint
        );
        let message = if added {
            format!("added `{rule}` to {list} in {FILE} on {m}, approved on {}", by.name)
        } else {
            format!("`{rule}` was in {list} in {FILE} on {m} already")
        };
        let done = PermissionAddResult {
            added: Some(added),
            device: Some(by.fingerprint.clone()),
            ..result(&request, &rule, &list)
        };
        Ok((message, jobparams::value(&done)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::tests::{device, sign};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-perms-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn adds_keeping_everything_else() {
        let d = tmp("keep");
        let f = d.join("settings.json");
        std::fs::write(&f, r#"{"model": "opus", "permissions": {"deny": ["Bash(rm:*)"], "allow": ["Read"]}, "z": 1}"#)
            .unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(add(&f, "permissions.allow", " Edit(//**/a.swift) ").unwrap());
        assert!(!add(&f, "permissions.allow", "Edit(//**/a.swift)").unwrap());
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(s["permissions"]["allow"], json!(["Read", "Edit(//**/a.swift)"]));
        assert_eq!(s["permissions"]["deny"], json!(["Bash(rm:*)"]));
        let keys: Vec<&String> = s.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "permissions", "z"]);
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o644);
    }

    #[cfg(unix)]
    #[test]
    fn a_new_auto_mode_list_keeps_the_defaults() {
        let d = tmp("auto");
        let f = d.join("sub/settings.json");
        assert!(add(&f, "autoMode.allow", "James wants the Mac key change").unwrap());
        let s: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(s["autoMode"]["allow"], json!(["$defaults", "James wants the Mac key change"]));
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(remove(&f, "autoMode.allow", "$defaults").is_err());
        assert!(add(&f, "autoMode.allow", "$defaults").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn writes_through_a_symlink() {
        let d = tmp("link");
        let real = d.join("dotfiles-settings.json");
        std::fs::write(&real, "{}").unwrap();
        let link = d.join("settings.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        add(&link, "permissions.allow", "Bash(gh pr view:*)").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("gh pr view"));
    }

    #[test]
    fn never_writes_over_a_file_it_cannot_read() {
        let d = tmp("bad");
        let f = d.join("settings.json");
        std::fs::write(&f, "{not json").unwrap();
        assert!(add(&f, "permissions.allow", "Read").is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{not json");
        std::fs::write(&f, r#"{"permissions": {"allow": "Read"}}"#).unwrap();
        assert!(add(&f, "permissions.allow", "Edit").is_err());
        assert!(add(&f, "permissions.nope", "Edit").is_err());
        assert!(add(&f, "permissions.ask", "two\nlines").is_err());
    }

    #[test]
    fn lists_by_short_or_full_name_and_only_the_lists() {
        assert_eq!(full_list("allow").unwrap(), "permissions.allow");
        assert_eq!(full_list("deny").unwrap(), "permissions.deny");
        assert_eq!(full_list("permissions.ask").unwrap(), "permissions.ask");
        assert_eq!(full_list("autoMode.environment").unwrap(), "autoMode.environment");
        assert!(full_list("autoMode.soft_deny").is_err() && full_list("env").is_err() && full_list("").is_err());
        let d = tmp("lists");
        let f = d.join("settings.json");
        std::fs::write(&f, r#"{"env": {"API_KEY": "sk-secret"}, "permissions": {"deny": ["C"]}}"#).unwrap();
        let l = Value::Object(lists(&f).unwrap());
        assert_eq!(l["permissions.deny"], json!(["C"]));
        assert_eq!(l["autoMode.allow"], json!([]));
        assert_eq!(l.as_object().unwrap().len(), 5);
        assert!(!l.to_string().contains("sk-secret"));
    }

    #[test]
    fn removes_only_from_lists_that_allow() {
        let d = tmp("rm");
        let f = d.join("settings.json");
        std::fs::write(&f, r#"{"permissions": {"allow": ["A", "B"], "deny": ["C"], "ask": ["D"]}}"#).unwrap();
        assert!(remove(&f, "permissions.allow", "A").unwrap());
        assert!(!remove(&f, "permissions.allow", "A").unwrap());
        assert!(remove(&f, "permissions.deny", "C").is_err());
        assert!(remove(&f, "permissions.ask", "D").is_err());
        let left: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(left["permissions"], json!({"allow": ["B"], "deny": ["C"], "ask": ["D"]}));
    }

    struct Fixture {
        perms: Arc<Permissions>,
        sk: p256::ecdsa::SigningKey,
        fp: String,
        dir: PathBuf,
    }

    fn fixture(name: &str) -> Fixture {
        let dir = tmp(name);
        let allow_file = dir.join("node-allow.toml");
        let (sk, dev) = device(7);
        let fp = dev.fingerprint.clone();
        crate::wakes::pin_device(&allow_file, dev, "ws_1").unwrap();
        let perms = Permissions::new(Options {
            allow_file,
            machine: "studio".into(),
            settings: dir.join("home/.claude/settings.json"),
            state_dir: dir.join("state"),
            nonces: Arc::new(Nonces::default()),
            joined: crate::joined::Joined::none(),
        });
        Fixture { perms, sk, fp, dir }
    }

    fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
    }

    fn payload(nonce: &str) -> Value {
        json!({"file": FILE, "list": "permissions.allow", "machine": "studio", "nonce": nonce,
               "op": KIND, "request": "perm_12", "rule": "Edit(//**/DeviceKey.swift)", "ts": now(), "ws": "ws_1"})
    }

    fn job(id: i64, signed: Value, change: impl FnOnce(&mut Value)) -> Command {
        let mut params = json!({"request": "perm_12", "rule": "Edit(//**/DeviceKey.swift)", "list": "permissions.allow",
                                "file": FILE, "channel": 4841, "handle": "loupe", "signed": signed});
        change(&mut params);
        Command {
            id,
            kind: KIND.into(),
            params: crate::jobs::wire(KIND, &params),
            machine: Some("studio".into()),
            created_at: None,
            created_by: Some("james".into()),
        }
    }

    #[tokio::test]
    async fn adds_what_a_pinned_device_signed_once() {
        let f = fixture("job");
        let n = |i: u8| format!("{:032x}", i);
        let out = f.perms.perform(&job(1, sign(&f.sk, &f.fp, &payload(&n(1))), |_| {})).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let s: Value =
            serde_json::from_str(&std::fs::read_to_string(f.dir.join("home/.claude/settings.json")).unwrap()).unwrap();
        assert_eq!(s["permissions"]["allow"], json!(["Edit(//**/DeviceKey.swift)"]));
        assert!(std::fs::read_to_string(f.dir.join("state/permissions.log")).unwrap().contains("perm_12"));
        // the same request again (core sends a running job again after a reconnect): in, nothing written
        let written = std::fs::read_to_string(f.dir.join("home/.claude/settings.json")).unwrap();
        let again = f.perms.perform(&job(2, sign(&f.sk, &f.fp, &payload(&n(2))), |_| {})).await;
        assert_eq!(again.status, "done", "{}", again.message);
        assert_eq!(again.result.unwrap()["added"], json!(false));
        assert_eq!(std::fs::read_to_string(f.dir.join("home/.claude/settings.json")).unwrap(), written);
        // that request for another rule: refused, signed or not
        let other = f.perms.perform(&job(4, Value::Null, |p| p["rule"] = json!("Bash"))).await;
        assert_eq!(other.status, "failed");
        assert!(other.message.contains("another rule"), "{}", other.message);
        // and after a restart, from the record on disk
        let reloaded = Permissions::new(Options {
            allow_file: f.dir.join("node-allow.toml"),
            machine: "studio".into(),
            settings: f.dir.join("home/.claude/settings.json"),
            state_dir: f.dir.join("state"),
            nonces: Arc::new(Nonces::default()),
            joined: crate::joined::Joined::none(),
        });
        let out = reloaded.perform(&job(3, Value::Null, |_| {})).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert!(out.message.contains("added before"), "{}", out.message);
        let other = reloaded.perform(&job(5, Value::Null, |p| p["list"] = json!("autoMode.allow"))).await;
        assert!(other.message.contains("another rule"), "{}", other.message);
    }

    #[tokio::test]
    async fn adds_an_approval_core_kept_while_this_node_was_away() {
        // James, thread 1018 [13734]: approved on his iPhone while mac-m4 was offline, it comes hours later
        let f = fixture("queued");
        let mut p = payload(&format!("{:032x}", 1));
        p["ts"] = json!(now() - 3 * 60 * 60);
        let out = f.perms.perform(&job(1, sign(&f.sk, &f.fp, &p), |_| {})).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert_eq!(out.result.unwrap()["added"], json!(true));
        // over a day: refused, saying so
        let mut p = payload(&format!("{:032x}", 2));
        p["ts"] = json!(now() - QUEUED_FOR - 60);
        p["request"] = json!("perm_13");
        let out = f.perms.perform(&job(2, sign(&f.sk, &f.fp, &p), |j| j["request"] = json!("perm_13"))).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.contains("waited for this node"), "{}", out.message);
    }

    #[tokio::test]
    async fn refuses_what_doesnt_match_or_isnt_signed() {
        let f = fixture("refuse");
        let n = |i: u8| format!("{:032x}", i);
        let settings = f.dir.join("home/.claude/settings.json");
        // no signature
        let mut unsigned = job(1, Value::Null, |_| {});
        unsigned.params.as_object_mut().unwrap().remove("signed");
        assert!(f.perms.perform(&unsigned).await.message.contains("signed"));
        // signed for another rule, list or request than the job's
        for (i, (k, v)) in [
            ("rule", json!("Bash")),
            ("list", json!("autoMode.allow")),
            ("request", json!("perm_13")),
            ("file", json!("~/.claude/settings.local.json")),
        ]
        .into_iter()
        .enumerate()
        {
            let signed = sign(&f.sk, &f.fp, &payload(&n(10 + i as u8)));
            let out = f.perms.perform(&job(10 + i as i64, signed, |p| p[k] = v.clone())).await;
            assert_eq!(out.status, "failed", "{k}");
            assert!(out.message.contains("doesn't match"), "{k}: {}", out.message);
        }
        // another file, signed as such: still only settings.json
        let mut p = payload(&n(20));
        p["file"] = json!("~/.claude/settings.local.json");
        let out = f.perms.perform(&job(20, sign(&f.sk, &f.fp, &p), |j| j["file"] = p["file"].clone())).await;
        assert!(out.message.contains("only in"), "{}", out.message);
        // signed as another op, machine, over a day ago (longer than core keeps one for this node), or ahead
        for (i, (k, v)) in [
            ("op", json!("terminal.open")),
            ("machine", json!("nixos")),
            ("ts", json!(now() - QUEUED_FOR - 60)),
            ("ts", json!(now() + 600)),
        ]
        .into_iter()
        .enumerate()
        {
            let mut p = payload(&n(30 + i as u8));
            p[k] = v;
            assert_eq!(
                f.perms.perform(&job(30 + i as i64, sign(&f.sk, &f.fp, &p), |_| {})).await.status,
                "failed",
                "{k}"
            );
        }
        // a device that isn't pinned here
        let (other, odev) = device(9);
        let out = f.perms.perform(&job(40, sign(&other, &odev.fingerprint, &payload(&n(40))), |_| {})).await;
        assert!(out.message.contains("hasn't joined"), "{}", out.message);
        // a signature that isn't the device's, and a nonce used before
        let mut forged = sign(&f.sk, &f.fp, &payload(&n(50)));
        forged["signature"] = json!("AAAA");
        assert_eq!(f.perms.perform(&job(50, forged, |_| {})).await.status, "failed");
        let signed = sign(&f.sk, &f.fp, &payload(&n(51)));
        assert_eq!(f.perms.perform(&job(51, signed.clone(), |p| p["rule"] = json!("Bash"))).await.status, "failed");
        let out = f.perms.perform(&job(52, signed, |_| {})).await;
        assert!(out.message.contains("used before"), "{}", out.message);
        assert!(!settings.exists(), "nothing written by any of these");
        // the machine says no
        std::fs::write(f.dir.join("node-allow.toml"), {
            let t = std::fs::read_to_string(f.dir.join("node-allow.toml")).unwrap();
            format!("permission_grants = false\n{t}")
        })
        .unwrap();
        let out = f.perms.perform(&job(60, sign(&f.sk, &f.fp, &payload(&n(60))), |_| {})).await;
        assert!(out.message.contains("permission_grants"), "{}", out.message);
        assert!(!settings.exists());
    }

    #[tokio::test]
    async fn lists_without_a_signature() {
        let f = fixture("list");
        let settings = f.dir.join("home/.claude/settings.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, r#"{"env": {"TOKEN": "x"}, "permissions": {"allow": ["Read"]}}"#).unwrap();
        let cmd = Command {
            id: 1,
            kind: LIST_KIND.into(),
            params: json!({}),
            machine: Some("studio".into()),
            created_at: None,
            created_by: None,
        };
        let out = f.perms.perform(&cmd).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let r = out.result.unwrap();
        assert_eq!(r["lists"]["permissions.allow"], json!(["Read"]));
        assert!(!r.to_string().contains("TOKEN"));
        let elsewhere = Command { machine: Some("nixos".into()), ..cmd };
        assert_eq!(f.perms.perform(&elsewhere).await.status, "failed");
    }

    fn job_fixture(kind: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Each kind's job as core sends it, through its message: permission.add's reaches the signature check, with
    /// the fields matched against what was signed as core sent them; permission.list's answers as the fixture has it.
    #[tokio::test]
    async fn the_fixtures_jobs() {
        let add = job_fixture(KIND);
        let p: PermissionAddParams = jobparams::params(&crate::jobs::fixture_params(KIND)).unwrap();
        let today = jobparams::value(&p);
        for k in ["request", "rule", "list", "file", "channel", "handle", "signed"] {
            assert_eq!(today[k], add["params"][k], "{k}");
        }
        let f = fixture("fixtures");
        let cmd = Command {
            id: 1,
            kind: KIND.into(),
            params: crate::jobs::fixture_params(KIND),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = f.perms.perform(&cmd).await;
        assert!(out.status == "failed" && out.message.contains("hasn't joined"), "{}", out.message);
        let done = PermissionAddResult {
            added: Some(true),
            device: Some("1A2B-3C4D-5E6F-7A8B".into()),
            ..PermissionAddResult {
                request: p.request.clone(),
                rule: p.rule.clone(),
                list: p.list.clone(),
                file: p.file.clone(),
                ..Default::default()
            }
        };
        assert_eq!(jobparams::value(&done), add["result"]);
        let bad = Command { params: json!({"request": {"id": "perm_1"}, "rule": ["Read"]}), ..cmd };
        let out = f.perms.perform(&bad).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("PermissionAddParams: "), "{}", out.message);

        let list = job_fixture(LIST_KIND);
        let settings = f.dir.join("home/.claude/settings.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let text = r#"{"permissions": {"allow": ["Bash(git status:*)", "Read"], "deny": ["Bash(rm -rf:*)"]},
                       "autoMode": {"allow": ["$defaults"]}, "env": {"TOKEN": "x"}}"#;
        std::fs::write(&settings, text).unwrap();
        let cmd = Command {
            id: 2,
            kind: LIST_KIND.into(),
            params: crate::jobs::fixture_params(LIST_KIND),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = f.perms.perform(&cmd).await;
        assert_eq!(out.result, Some(list["result"].clone()), "{}", out.message);
    }
}
