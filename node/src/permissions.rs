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
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};
use tracing::{info, warn};

use crate::config;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::signed::{self, Here, Nonces};
use crate::wakes::Allow;

/// The job kind: a rule added, signed by a pinned device.
pub const KIND: &str = "permission.add";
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

/// The job kind that lets agents run in a folder a spawn asked for (James, thread 1018 [6064]): signed by a
/// pinned device as `permission.add` is, then made and added to node-allow.toml's folders.
pub const FOLDER_KIND: &str = "folder.allow";

pub fn is_permission_kind(kind: &str) -> bool {
    kind == KIND || kind == LIST_KIND || kind == FOLDER_KIND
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

/// Each list's rules, in [`LISTS`]' order (empty lists left out).
pub fn rules(path: &Path) -> Result<Vec<(&'static str, Vec<String>)>, String> {
    let settings = read(path)?;
    let mut out = vec![];
    for list in LISTS {
        let have: Vec<String> = list_in(&settings, list)?
            .map(|a| a.iter().map(|r| r.as_str().map(str::to_string).unwrap_or_else(|| r.to_string())).collect())
            .unwrap_or_default();
        if !have.is_empty() {
            out.push((list, have));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------------------- the record

/// One line appended to the node's permissions log (owner-only JSON lines): what changed, and who said so.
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
    /// The folders allowed, by request, as `used` keeps rules.
    folders: Mutex<Used>,
}

impl Permissions {
    pub fn new(opts: Options) -> Arc<Permissions> {
        let used = Used::load(opts.state_dir.join("permissions-added"));
        let folders = Used::load(opts.state_dir.join("folders-allowed"));
        Arc::new(Permissions { opts, used: Mutex::new(used), folders: Mutex::new(folders) })
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        // the devices a signature may come from: pinned here, and the signer if it joined
        let devices = match (cmd.params.get("signed").filter(|v| !v.is_null()), Allow::load(&self.opts.allow_file)) {
            (Some(signed), Ok(allow)) => self.opts.joined.devices(signed, &allow).await,
            (_, Ok(allow)) => allow.devices,
            _ => vec![],
        };
        let done = match cmd.kind.as_str() {
            LIST_KIND => self.list(cmd),
            FOLDER_KIND => self.allow_folder(cmd, &devices),
            _ => self.add(cmd, &devices),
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
        Ok((format!("{n} rules in {FILE} on {m}"), json!({"machine": m, "file": FILE, "lists": lists})))
    }

    /// `folder.allow`: a folder a spawn asked for, allowed on a person's device. Checked as `permission.add`
    /// is (the signature, the request once), then made and added to node-allow.toml's folders. Never `/` or
    /// the home folder itself: an agent there could reach everything.
    fn allow_folder(&self, cmd: &Command, devices: &[signed::Device]) -> Result<(String, Value), String> {
        let m = &self.opts.machine;
        if let Some(other) = cmd.machine.as_deref().filter(|x| x != m) {
            return Err(format!("this is for machine {other}; this node is on {m}"));
        }
        let field = |k: &str| cmd.params.get(k).cloned().unwrap_or(Value::Null);
        let folder = field("folder").as_str().unwrap_or_default().to_string();
        // the same job again (core sends running ones again after a reconnect): it's in, nothing to write
        if let Some((_, was)) = self.folders.lock().unwrap().get(field("request").as_str().unwrap_or_default()) {
            if *was != folder {
                return Err(format!("request {} was allowed here before, for another folder", field("request")));
            }
            return Ok((
                format!("agents may run in {folder} on {m}: request {} was allowed before", field("request")),
                json!({"request": field("request"), "folder": folder, "added": false, "again": true}),
            ));
        }
        let allow = Allow::load(&self.opts.allow_file)?;
        let signed = cmd
            .params
            .get("signed")
            .filter(|v| !v.is_null())
            .ok_or_else(|| format!("allowing a folder has to be signed by a device {m} trusts"))?;
        let here = Here { machine: m, workspace: allow.workspace.as_deref(), devices };
        let v = signed::verify(signed, FOLDER_KIND, &here, &self.opts.nonces)?;
        v.matches(&[("request", field("request")), ("folder", field("folder"))])?;
        let request =
            field("request").as_str().filter(|r| !r.is_empty()).ok_or("the job names no request")?.to_string();
        let path = config::expand(Path::new(&folder));
        if !path.is_absolute() {
            return Err(format!("the folder {folder} isn't an absolute path"));
        }
        if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err(format!("the folder {folder} climbs out with .."));
        }
        if path.parent().is_none() || path == config::home() {
            return Err(format!("{folder} is too wide to let agents run in: name a folder inside it"));
        }
        let mut used = self.folders.lock().unwrap();
        if used.get(&request).is_some() {
            return Err(format!("request {request} was allowed here before"));
        }
        std::fs::create_dir_all(&path).map_err(|e| format!("making {folder}: {e}"))?;
        crate::wakes::allow_folder(&self.opts.allow_file, &folder)?;
        used.mark(&request, "folders", &folder)?;
        drop(used);
        let by = &v.device;
        log(
            &log_file(&self.opts.state_dir),
            json!({"op": FOLDER_KIND, "request": request, "folder": folder, "device": by.fingerprint,
                   "handle": field("handle"), "thread": field("thread")}),
        );
        info!("agents may run in {folder} now, allowed by {} ({})", by.name, by.fingerprint);
        Ok((
            format!("agents may run in {folder} on {m} now, allowed on {}", by.name),
            json!({"request": request, "folder": folder, "added": true, "device": by.fingerprint}),
        ))
    }

    /// `permission.add`: checked (module docs), then written.
    fn add(&self, cmd: &Command, devices: &[signed::Device]) -> Result<(String, Value), String> {
        let m = &self.opts.machine;
        if let Some(other) = cmd.machine.as_deref().filter(|x| x != m) {
            return Err(format!("this is for machine {other}; this node is on {m}"));
        }
        let field = |k: &str| cmd.params.get(k).cloned().unwrap_or(Value::Null);
        let text = |k: &str| field(k).as_str().unwrap_or_default().to_string();
        // the same job again (core sends running ones again after a reconnect): it's in, nothing to write
        if let Some((list, rule)) = self.used.lock().unwrap().get(&text("request")) {
            if (list.as_str(), rule.as_str()) != (text("list").as_str(), text("rule").as_str()) {
                return Err(format!("request {} was added here before, for another rule", text("request")));
            }
            let message =
                format!("`{rule}` is in {list} in {FILE} on {m}: request {} was added before", text("request"));
            return Ok((
                message,
                json!({"request": text("request"), "rule": rule, "list": list, "file": FILE,
                                       "added": false, "again": true}),
            ));
        }
        let allow = Allow::load(&self.opts.allow_file)?;
        if allow.permission_grants == Some(false) {
            return Err(format!(
                "{m} takes no permission rules from the apps (node-allow.toml: permission_grants = false)"
            ));
        }
        let signed = cmd
            .params
            .get("signed")
            .filter(|v| !v.is_null())
            .ok_or_else(|| format!("adding a permission rule has to be signed by a device {m} trusts"))?;
        let here = Here { machine: m, workspace: allow.workspace.as_deref(), devices };
        let v = signed::verify(signed, KIND, &here, &self.opts.nonces)?;
        v.matches(&[
            ("request", field("request")),
            ("rule", field("rule")),
            ("list", field("list")),
            ("file", field("file")),
        ])?;
        let request =
            field("request").as_str().filter(|r| !r.is_empty()).ok_or("the job names no request")?.to_string();
        if field("file").as_str() != Some(FILE) {
            return Err(format!("rules go only in {FILE} here"));
        }
        let list = field("list").as_str().unwrap_or_default().to_string();
        split_list(&list)?;
        let rule = clean_rule(field("rule").as_str().unwrap_or_default())?;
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
                   "device": by.fingerprint, "handle": field("handle"), "thread": field("thread")}),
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
        Ok((
            message,
            json!({"request": request, "rule": rule, "list": list, "file": FILE, "added": added,
                            "device": by.fingerprint}),
        ))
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
        assert_eq!(
            rules(&f).unwrap(),
            vec![
                ("permissions.allow", vec!["B".to_string()]),
                ("permissions.ask", vec!["D".to_string()]),
                ("permissions.deny", vec!["C".to_string()])
            ]
        );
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
                                "file": FILE, "thread": 4841, "handle": "loupe", "signed": signed});
        change(&mut params);
        Command { id, kind: KIND.into(), params, machine: Some("studio".into()), created_by: Some("james".into()) }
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
        // signed as another op, machine, or too long ago
        for (i, (k, v)) in [("op", json!("terminal.open")), ("machine", json!("nixos")), ("ts", json!(now() - 600))]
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

    fn folder_payload(nonce: &str, request: &str, folder: &str) -> Value {
        json!({"folder": folder, "machine": "studio", "nonce": nonce, "op": FOLDER_KIND, "request": request,
               "ts": now(), "ws": "ws_1"})
    }

    fn folder_job(id: i64, request: &str, folder: &str, signed: Value) -> Command {
        let params = json!({"request": request, "folder": folder, "handle": "synth", "thread": 1018, "signed": signed});
        Command { id, kind: FOLDER_KIND.into(), params, machine: Some("studio".into()), created_by: Some("james".into()) }
    }

    #[tokio::test]
    async fn allows_a_folder_a_pinned_device_signed_for_once() {
        let f = fixture("folder");
        let n = |i: u8| format!("{:032x}", i);
        let folder = f.dir.join("work/sheepbench").to_string_lossy().into_owned();
        // unsigned, or signed for another folder: refused, and nothing made
        assert!(f.perms.perform(&folder_job(1, "fold_3", &folder, Value::Null)).await.message.contains("signed"));
        let other = sign(&f.sk, &f.fp, &folder_payload(&n(1), "fold_3", "/tmp/elsewhere"));
        let out = f.perms.perform(&folder_job(2, "fold_3", &folder, other)).await;
        assert!(out.status == "failed" && out.message.contains("doesn't match"), "{}", out.message);
        assert!(!Path::new(&folder).exists());
        // signed: made, and agents may run in it
        let signed = sign(&f.sk, &f.fp, &folder_payload(&n(2), "fold_3", &folder));
        let out = f.perms.perform(&folder_job(3, "fold_3", &folder, signed)).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert!(Path::new(&folder).is_dir());
        assert!(Allow::load(&f.dir.join("node-allow.toml")).unwrap().check_folder(&folder).is_ok());
        assert!(std::fs::read_to_string(f.dir.join("state/permissions.log")).unwrap().contains("fold_3"));
        // the same request again: in already; for another folder: refused
        let again = f.perms.perform(&folder_job(4, "fold_3", &folder, Value::Null)).await;
        assert_eq!(again.status, "done", "{}", again.message);
        assert_eq!(again.result.unwrap()["again"], json!(true));
        let elsewhere = f.perms.perform(&folder_job(5, "fold_3", "/tmp/elsewhere", Value::Null)).await;
        assert!(elsewhere.message.contains("another folder"), "{}", elsewhere.message);
    }

    #[tokio::test]
    async fn never_allows_the_whole_disk_or_home() {
        let f = fixture("wide");
        let n = |i: u8| format!("{:032x}", i);
        for (i, wide) in ["/", "~", "relative/path"].into_iter().enumerate() {
            let request = format!("fold_{}", 20 + i);
            let signed = sign(&f.sk, &f.fp, &folder_payload(&n(30 + i as u8), &request, wide));
            let out = f.perms.perform(&folder_job(20 + i as i64, &request, wide, signed)).await;
            assert_eq!(out.status, "failed", "{wide}");
            assert!(out.message.contains("too wide") || out.message.contains("absolute"), "{wide}: {}", out.message);
        }
        assert!(Allow::load(&f.dir.join("node-allow.toml")).unwrap().roots().is_empty());
    }
}
