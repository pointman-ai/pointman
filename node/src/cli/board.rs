//! P3 of the CLI's switch to Rust (MB-332, docs/dev/rust-cli-switch.md): the board and file verbs,
//! with the Python `pointman`'s arguments, help and printed lines (cli.py's `cmd_push`, `cmd_sync`,
//! `cmd_projects`, `cmd_tasks`, `cmd_pair`, and agent/channel.py). What stays on Python passes
//! through: `projects check` (offline, on cairn's parser), `sync` itself, and `pair` where core's
//! data is on this machine.

pub mod build;
pub mod channel;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::{self, Core};
use crate::config;
use build::{Build, Profile};

// ---------------------------------------------------------------- arguments

#[derive(Args)]
pub struct PushArgs {
    pub paths: Vec<String>,
    #[arg(long, short = 'm', help = "what to look at, shown with the item in the app")]
    pub caption: Option<String>,
    #[arg(long, help = "who published it (e.g. claude)")]
    pub by: Option<String>,
    #[arg(long, help = "post it in this thread")]
    pub thread: Option<i64>,
    #[arg(long, help = "start a new thread here ('#scene', '@james') ...")]
    pub channel: Option<String>,
    #[arg(long, help = "... with this title")]
    pub title: Option<String>,
    #[arg(long, help = "keep publishing it into the thread whenever it changes")]
    pub watch: bool,
    #[arg(long, help = "with --watch: also post what's there now")]
    pub existing: bool,
    #[arg(long, help = "what's watched, and into which thread")]
    pub watching: bool,
    #[arg(long, value_name = "ID", help = "stop watching one (its id from --watching)")]
    pub unwatch: Option<String>,
}

/// `pointman sync …`: its old names (add, list, remove) are `push`'s now; the rest is Python's.
#[derive(Args)]
pub struct SyncArgs {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub rest: Vec<String>,
}

#[derive(Args)]
pub struct ProjectsArgs {
    #[arg(value_parser = ["export", "apply", "check", "list"])]
    pub action: String,
    #[arg(help = "export: a project key (MB) or 'workspace'; apply: a file (projects.toml is the workspace file); \
                  check: files")]
    pub files: Vec<String>,
    #[arg(short = 'o', long, help = "export: write to this file instead of stdout")]
    pub output: Option<PathBuf>,
    #[arg(long, help = "apply: let the file win (no revision check; nothing dropped)")]
    pub force: bool,
    #[arg(long, help = "apply: don't write the applied file (refs, states) back")]
    pub no_write: bool,
    #[arg(long, help = "a person's or agent's token (default $MB_TOKEN)")]
    pub token: Option<String>,
    #[arg(long, help = "core's URL (default $MB_SERVER, else this machine's agent.toml)")]
    pub server: Option<String>,
}

#[derive(Args)]
pub struct TasksArgs {
    #[arg(value_parser = ["search"])]
    pub action: String,
    #[arg(required = true, help = "a number or ref (286, MB-286), or words")]
    pub query: Vec<String>,
    #[arg(long, help = "only this project (its key, MB)")]
    pub project: Option<String>,
    #[arg(long, help = "done and cancelled ones too")]
    pub all: bool,
    #[arg(long, help = "only ones you own or do")]
    pub mine: bool,
    #[arg(long, default_value_t = 20)]
    pub limit: i64,
    #[arg(long, help = "the items as JSON")]
    pub json: bool,
    #[arg(long, help = "a person's or agent's token (default $POINTMAN_TOKEN, else agent.toml's projects_token)")]
    pub token: Option<String>,
    #[arg(long, help = "core's URL (default $POINTMAN_SERVER, else this machine's agent.toml)")]
    pub server: Option<String>,
}

const DEFAULT_PORT: u16 = 8787;

#[derive(Args)]
pub struct PairArgs {
    #[arg(long, help = "URL the phone uses (default http://<this mac>.local:8787)")]
    pub url: Option<String>,
    #[arg(long, default_value = "iphone")]
    pub name: String,
    #[arg(long, default_value_t = DEFAULT_PORT)]
    pub port: u16,
    #[arg(long)]
    pub data: Option<String>,
}

#[derive(Args)]
pub struct ChannelArgs {
    #[arg(long, default_value = channel::NAME, hide_default_value = true,
          help = "the name it has in Claude Code's MCP config (default message-board-channel)")]
    pub name: String,
}

/// `push` on its own, for `sync add|list|remove`'s new names.
#[derive(Parser)]
#[command(name = "pointman push")]
struct PushOnly {
    #[command(flatten)]
    a: PushArgs,
}

// ---------------------------------------------------------------- agent.toml

/// What push reads from agent.toml (config.py's keys and defaults).
#[derive(Deserialize, Default)]
struct AgentToml {
    server: Option<String>,
    token: Option<String>,
    root: Option<String>,
    name: Option<String>,
    projects_token: Option<String>,
    ignore: Option<Vec<String>>,
    #[serde(default)]
    extra_ignore: Vec<String>,
    upload_parallel: Option<usize>,
    upload_part_mb: Option<u64>,
    min_free_gb: Option<f64>,
    blender: Option<String>,
    video: Option<toml::Table>,
    #[serde(default)]
    rules: Vec<RuleToml>,
}

#[derive(Deserialize)]
struct RuleToml {
    #[serde(rename = "match")]
    pattern: String,
    video: Option<toml::Table>,
}

const DEFAULT_IGNORE: &[&str] = &[
    ".*",
    "__pycache__",
    "node_modules",
    "*.egg-info",
    "site-packages",
    "*.cmproj",
    "*.tscproj",
    "*.fcpbundle",
    "*.app",
    "*.photoslibrary",
    "*.logicx",
    "*.blend1",
    "*.blend@",
    "~*",
    "review-notes.md",
];

/// This machine's agent.toml, as push uses it.
struct Setup {
    server: String,
    token: String,
    root: Option<PathBuf>,
    name: String,
    ignore: Vec<String>,
    upload_parallel: usize,
    upload_part_mb: u64,
    min_free_gb: f64,
    blender: String,
    video: Profile,
    rules: Vec<(String, Option<Profile>)>,
}

/// agent.toml's `projects_token`: a person's or agent's token for the board's own verbs.
pub(super) fn projects_token() -> Option<String> {
    agent_toml().ok().and_then(|(_, t)| t.projects_token).filter(|t| !t.is_empty())
}

fn agent_toml() -> Result<(PathBuf, AgentToml)> {
    let path = config::default_config_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        bail!("No agent config at {}. Run `pointman node setup` (or `pointman core setup-local`).", path.display())
    };
    let t = toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
    Ok((path, t))
}

fn setup() -> Result<Setup> {
    let (path, t) = agent_toml()?;
    let (Some(server), Some(token)) = (t.server, t.token) else {
        bail!("{} needs `server` and `token`", path.display())
    };
    let video = profile(t.video.as_ref(), &Profile::default());
    let rules = t.rules.into_iter().map(|r| (r.pattern, r.video.as_ref().map(|v| profile(Some(v), &video)))).collect();
    let mut ignore = t.ignore.unwrap_or_else(|| DEFAULT_IGNORE.iter().map(|s| s.to_string()).collect());
    ignore.extend(t.extra_ignore);
    Ok(Setup {
        server: server.trim_end_matches('/').to_string(),
        token: token.trim().to_string(),
        root: t.root.map(|r| config::expand(Path::new(&r))),
        name: t.name.or_else(config::short_hostname).unwrap_or_default(),
        ignore,
        upload_parallel: t.upload_parallel.unwrap_or(16),
        upload_part_mb: t.upload_part_mb.unwrap_or(8),
        min_free_gb: t.min_free_gb.unwrap_or(10.0),
        blender: t.blender.unwrap_or_else(|| "/Applications/Blender.app/Contents/MacOS/Blender".into()),
        video,
        rules,
    })
}

/// config.py's `_profile`: a `[video]` table over `base`.
fn profile(t: Option<&toml::Table>, base: &Profile) -> Profile {
    let text = |v: &toml::Value| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
    let Some(t) = t else { return base.clone() };
    Profile {
        height: t.get("height").and_then(|v| v.as_integer()).map(|h| h as u32).unwrap_or(base.height),
        bitrate: t.get("bitrate").map(text).unwrap_or_else(|| base.bitrate.clone()),
        audio_bitrate: t.get("audio_bitrate").map(text).unwrap_or_else(|| base.audio_bitrate.clone()),
    }
}

impl Setup {
    fn core(&self) -> Result<Core> {
        Core::new(&self.server, &self.token)
    }

    fn root(&self) -> Result<PathBuf> {
        match &self.root {
            Some(r) => Ok(r.clone()),
            None => bail!("agent.toml has no `root`: the folder whose work this machine publishes"),
        }
    }

    /// config.py's `ignored`: a part of the path matches one of the patterns.
    fn ignored(&self, rel: &str) -> bool {
        rel.split('/').any(|part| self.ignore.iter().any(|pat| fnmatch(part, pat)))
    }

    /// config.py's `video_profile`: the first rule matching the path, if it has a `video`.
    fn video_profile(&self, rel: &str) -> Profile {
        match self.rules.iter().find(|(pat, _)| fnmatch(rel, pat)) {
            Some((_, Some(p))) => p.clone(),
            _ => self.video.clone(),
        }
    }
}

/// Python's fnmatch (case-sensitive, as on macOS and Linux): `*`, `?`, `[seq]`, `[!seq]`.
fn fnmatch(name: &str, pat: &str) -> bool {
    // p starts just after '['; (matched, the class's length with its ']'), or None when it never closes
    fn class(p: &[char], c: char) -> Option<(bool, usize)> {
        let mut i = 0;
        let negate = p.first() == Some(&'!');
        if negate {
            i += 1;
        }
        let start = i;
        let mut hit = false;
        while i < p.len() && (p[i] != ']' || i == start) {
            if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
                hit |= p[i] <= c && c <= p[i + 2];
                i += 3;
            } else {
                hit |= p[i] == c;
                i += 1;
            }
        }
        (i < p.len()).then_some((hit != negate, i + 1))
    }
    fn go(n: &[char], p: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|k| go(&n[k..], &p[1..])),
            Some('?') => !n.is_empty() && go(&n[1..], &p[1..]),
            Some('[') => match class(&p[1..], *n.first().unwrap_or(&'\0')) {
                Some((ok, len)) => !n.is_empty() && ok && go(&n[1..], &p[1 + len..]),
                None => n.first() == Some(&'[') && go(&n[1..], &p[1..]),
            },
            Some(c) => n.first() == Some(c) && go(&n[1..], &p[1..]),
        }
    }
    let (n, p): (Vec<char>, Vec<char>) = (name.chars().collect(), pat.chars().collect());
    go(&n, &p)
}

// ---------------------------------------------------------------- push

pub fn push(a: PushArgs) -> Result<()> {
    // a folder kept published into a thread (James, thread 2255 [3395]: was `pointman sync
    // add|list|remove`, so `sync` can mean "match core")
    if a.watching {
        return watch_list(&setup()?);
    }
    if let Some(id) = &a.unwatch {
        return watch_remove(&setup()?, id);
    }
    if a.watch {
        if a.paths.len() != 1 {
            bail!("pointman push <folder or file> --watch: one at a time");
        }
        return watch_add(&setup()?, &a.paths[0], &a);
    }
    if a.paths.is_empty() {
        bail!("what to publish: pointman push <path>…");
    }
    let cfg = setup()?;
    let core = cfg.core()?;
    let mut post = None;
    if let Some(thread) = a.thread {
        post = Some(json!({"thread_id": thread, "text": a.caption}));
    } else if let Some(ch) = &a.channel {
        let Some(title) = &a.title else {
            bail!("--channel starts a new thread: give it a --title (or use --thread <id>)")
        };
        let id = super::post::channel_for(&core, ch)?["id"].clone();
        post = Some(json!({"channel_id": id, "title": title, "text": a.caption}));
    }
    let root = absolute(&cfg.root()?);
    let mut targets = Vec::new();
    for p in &a.paths {
        let path = absolute(&config::expand(Path::new(p)));
        if !path.starts_with(&root) {
            bail!("{p} isn't under {}", root.display());
        }
        if path.is_dir() {
            let mut found = Vec::new();
            walk(&path, &mut found);
            found.sort();
            targets.extend(
                found.into_iter().filter(|f| {
                    build::kind_of(f).is_some() && !cfg.ignored(&posix(f.strip_prefix(&root).unwrap_or(f)))
                }),
            );
        } else {
            targets.push(path);
        }
    }
    let files = Files::new(&cfg)?;
    for path in targets {
        let rel = posix(path.strip_prefix(&root).unwrap_or(&path));
        let out = publish_file(&cfg, &files, &root, &rel, a.caption.as_deref(), a.by.as_deref(), post.as_ref())?;
        let note = if out["deduped"].as_bool().unwrap_or(false) { " (unchanged)" } else { "" };
        let message = out["message_id"].as_i64().filter(|id| *id != 0);
        let at = message.map(|m| format!(", posted [{m}]")).unwrap_or_default();
        let line = format!("\r{rel}: v{}{note} -> asset {}{at}", plain(&out["number"]), plain(&out["asset_id"]));
        println!("{line:<60}");
        if let (Some(m), true) = (message, post.as_ref().is_some_and(|p| !p["channel_id"].is_null())) {
            // the rest of the files go in the same thread
            let thread = core.get(&format!("/v1/node/messages/{m}"))?["thread_id"].as_i64().filter(|t| *t != 0);
            post = Some(json!({"thread_id": thread.unwrap_or(m), "text": null}));
        }
    }
    if post.is_none() {
        println!("(published, not posted: add --thread <id>, or --channel '#…' --title '…', to post them)");
    }
    Ok(())
}

/// Absolute, with symlinks and `..` resolved where the path exists (Python's `Path.resolve()`).
fn absolute(p: &Path) -> PathBuf {
    let p = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    if let Ok(real) = p.canonicalize() {
        return real;
    }
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn posix(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// Every file under `dir` (Python's `rglob("*")`: into folders, but not through a link to one).
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, out),
            Ok(_) if p.is_file() => out.push(p),
            _ => {}
        }
    }
}

/// A value as Python's f-string prints it: strings without quotes.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        v => v.to_string(),
    }
}

/// The line `push` keeps rewriting while a file builds and uploads.
struct Reporter {
    rel: String,
    last: Mutex<String>,
}

impl Reporter {
    fn report(&self, stage: &str, frac: Option<f64>) {
        use std::io::Write;
        let line = match frac {
            Some(f) => format!("{stage} {:.0}%", f * 100.0),
            None => stage.to_string(),
        };
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if *last != line {
            print!("\r{}: {line:<24}", self.rel);
            let _ = std::io::stdout().flush();
            *last = line;
        }
    }
}

/// Uploads, as files.rs does them for the node, over HTTPS here.
struct Files {
    files: std::sync::Arc<crate::files::Files>,
    runtime: tokio::runtime::Runtime,
}

impl Files {
    fn new(cfg: &Setup) -> Result<Files> {
        let files = crate::files::Files::over_https(
            cfg.token.clone(),
            cfg.server.clone(),
            cfg.upload_parallel,
            cfg.upload_part_mb << 20,
        );
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        Ok(Files { files, runtime })
    }
}

/// publisher.py's `publish_file`: the file's proxies built, uploaded and published as a new version.
fn publish_file(
    cfg: &Setup,
    files: &Files,
    root: &Path,
    rel: &str,
    caption: Option<&str>,
    by: Option<&str>,
    post: Option<&Value>,
) -> Result<Value> {
    let src = root.join(rel);
    let st = std::fs::metadata(&src).with_context(|| format!("{}: no such file", src.display()))?;
    let reporter = Reporter { rel: rel.to_string(), last: Mutex::new(String::new()) };
    let report = |stage: &str, frac: Option<f64>| reporter.report(stage, frac);
    let work = workdir()?;
    let built = build(cfg, &src, rel, root, &work, &report);
    let out = built.and_then(|b| {
        let mtime = st
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let parts: Vec<&str> = rel.split('/').collect();
        let slug = if parts.len() > 1 { parts[0] } else { "misc" };
        let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        upload_and_publish(
            files,
            b,
            json!({
                "project": {"slug": slug, "name": slug},
                "asset": {"path": rel, "title": name},
                "caption": caption, "by": by, "post": post,
                "source": {"path": rel, "size": st.len(), "mtime": mtime, "host": cfg.name},
            }),
            &reporter,
        )
    });
    let _ = std::fs::remove_dir_all(&work);
    out
}

/// The cache's scratch folder for one file's build (publisher.py's `workdir`).
fn workdir() -> Result<PathBuf> {
    let cache = match config::env("AGENT_CACHE") {
        Some(p) => config::expand(Path::new(&p)),
        None if cfg!(target_os = "macos") => config::home().join("Library/Caches/message-board"),
        None => config::home().join(".cache/message-board"),
    };
    let base = cache.join("work");
    std::fs::create_dir_all(&base).with_context(|| format!("making {}", base.display()))?;
    for n in 0..100u32 {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos();
        let dir = base.join(format!("job-{:x}{:x}{n}", std::process::id(), nanos));
        if std::fs::create_dir(&dir).is_ok() {
            return Ok(dir);
        }
    }
    bail!("couldn't make a scratch folder in {}", base.display())
}

/// publisher.py's `build`: what each kind of file becomes.
fn build(cfg: &Setup, src: &Path, rel: &str, root: &Path, work: &Path, report: build::Progress) -> Result<Build> {
    match build::kind_of(src) {
        Some("video") => {
            check_disk(work.parent().unwrap_or(work), cfg.min_free_gb)?;
            build::build_video(src, work, report, &cfg.video_profile(rel), None)
        }
        Some("image") => build::build_image(src, work, report),
        Some("audio") => build::build_audio(src, work, report),
        Some("page") => build::build_page(src, root, work, report),
        Some("model") => build::build_model(src, work, report, &cfg.blender),
        Some("document") => build::build_document(src, work, report),
        _ => {
            let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            bail!("don't know how to publish {ext} files")
        }
    }
}

fn check_disk(dir: &Path, min_free_gb: f64) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a NUL-terminated path and a statvfs to fill
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return Ok(());
    }
    let free = s.f_bavail as f64 * s.f_frsize as f64 / 1e9;
    if free < min_free_gb {
        bail!(
            "only {free:.0} GB free on the Mac (min_free_gb = {}); skipping so the disk doesn't fill",
            py_g(min_free_gb)
        );
    }
    Ok(())
}

/// Python's `{:g}` for a setting: 10.0 is "10", 2.5 is "2.5".
fn py_g(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e16 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// publisher.py's `upload_and_publish`: each file once (4 side by side), then the publish.
fn upload_and_publish(files: &Files, b: Build, mut body: Value, reporter: &Reporter) -> Result<Value> {
    let mut unique: Vec<(PathBuf, String, u64)> = Vec::new();
    for f in &b.files {
        if !unique.iter().any(|(p, _, _)| *p == f.path) {
            let size = std::fs::metadata(&f.path).map(|m| m.len()).unwrap_or(0);
            unique.push((f.path.clone(), f.mime.clone(), size));
        }
    }
    let total = unique.iter().map(|(_, _, s)| s).sum::<u64>().max(1) as f64;
    let sent = Mutex::new(vec![0.0f64; unique.len()]);
    let shas: Vec<String> = files.runtime.block_on(async {
        futures_util::stream::iter(unique.iter().enumerate())
            .map(|(i, (path, mime, size))| {
                let sent = &sent;
                async move {
                    let progress = move |frac: f64| {
                        let mut s = sent.lock().unwrap_or_else(|e| e.into_inner());
                        s[i] = frac * *size as f64;
                        let done: f64 = s.iter().sum();
                        drop(s);
                        reporter.report("upload", Some(done / total));
                    };
                    files.files.upload(path, Some(mime), &progress).await
                }
            })
            .buffered(4)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_>>()
    })?;
    let entries: Vec<Value> = b
        .files
        .iter()
        .map(|f| {
            let n = unique.iter().position(|(p, _, _)| *p == f.path).unwrap_or(0);
            json!({
                "role": f.role, "sha256": shas[n], "name": f.name, "path": f.rel, "mime": f.mime,
                "size": unique[n].2, "width": f.width, "height": f.height, "duration": f.duration,
            })
        })
        .collect();
    body["asset"]["kind"] = b.kind.into();
    body["meta"] = Value::Object(b.meta);
    body["files"] = entries.into();
    reporter.report("publish", None);
    files.runtime.block_on(files.files.core("POST", "/v1/node/publish", Some(&body)))
}

// ---------------------------------------------------------------- watching (was `sync`)

fn watch_list(cfg: &Setup) -> Result<()> {
    let rows = cfg.core()?.get("/v1/node/syncs")?;
    let rows = rows.as_array().cloned().unwrap_or_default();
    for s in &rows {
        let paused = if s["paused"].as_bool().unwrap_or(false) { "  [paused]" } else { "" };
        println!(
            "{:>3}  {:<40} → “{}” (thread {}) in {}{paused}",
            plain(&s["id"]),
            plain(&s["path"]),
            plain(&s["thread_title"]),
            plain(&s["thread_id"]),
            plain(&s["channel_title"])
        );
    }
    if rows.is_empty() {
        println!("nothing is watched: pointman push <folder> --watch --channel '#scene' --title 'Renders'");
    }
    Ok(())
}

fn watch_remove(cfg: &Setup, id: &str) -> Result<()> {
    cfg.core()?.call("DELETE", &format!("/v1/node/syncs/{}", api::part(id)), None)?;
    println!("stopped watching {id}");
    Ok(())
}

fn watch_add(cfg: &Setup, target: &str, a: &PushArgs) -> Result<()> {
    let core = cfg.core()?;
    let mut path = config::expand(Path::new(target));
    if path.is_absolute() {
        let root = cfg.root()?;
        match absolute(&path).strip_prefix(absolute(&root)) {
            Ok(rel) => path = rel.to_path_buf(),
            Err(_) => bail!("{target} isn't under {}", root.display()),
        }
    }
    let mut body = json!({"path": posix(&path), "include_existing": a.existing});
    if let Some(thread) = a.thread {
        body["thread_id"] = thread.into();
    } else if let Some(ch) = &a.channel {
        body["channel_id"] = super::post::channel_for(&core, ch)?["id"].clone();
        body["title"] = json!(a.title);
    } else {
        bail!("where to: --thread <id>, or --channel '#…' [--title '…'] for a new thread");
    }
    let (status, s) = core.request("POST", "/v1/node/syncs", Some(&body), &[])?;
    if status >= 400 {
        bail!("POST /v1/node/syncs -> {status}: {}", plain(&s["message"]));
    }
    println!(
        "watching {}: {} → “{}” (thread {}) in {} (pointman push --unwatch {} stops it)",
        plain(&s["id"]),
        plain(&s["path"]),
        plain(&s["thread_title"]),
        plain(&s["thread_id"]),
        plain(&s["channel_title"]),
        plain(&s["id"])
    );
    Ok(())
}

/// main()'s mapping of `sync add|list|remove` to `push`'s new names. Any other `sync` was to make this
/// node match core, which `pointman upgrade` does (MB-305).
pub fn sync(rest: Vec<String>) -> Result<()> {
    let Some(new) = sync_as_push(&rest) else {
        eprintln!("pointman sync: `pointman upgrade` does that: Pointman itself, then every extension");
        std::process::exit(1);
    };
    if unsafe { libc::isatty(2) } == 1 {
        // the new name, without the arguments that came after the old one
        let shown = &new[..new.len() - rest.len().saturating_sub(if rest[0] == "list" { 1 } else { 2 })];
        eprintln!(
            "(`pointman sync {}` is now `pointman {}`; the old name keeps working for now)",
            rest[0],
            shown.join(" ")
        );
    }
    push(PushOnly::parse_from(std::iter::once("pointman push".to_string()).chain(new.into_iter().skip(1))).a)
}

/// `sync add X …` is `push X --watch …`, `sync list …` is `push --watching …`, `sync remove X …` is
/// `push --unwatch X …`; None for anything else.
fn sync_as_push(rest: &[String]) -> Option<Vec<String>> {
    let verb = rest.first()?.as_str();
    let (target, more): (Vec<String>, &[String]) = match verb {
        "add" | "remove" => (rest.get(1).cloned().into_iter().collect(), rest.get(2..).unwrap_or_default()),
        "list" => (vec![], &rest[1..]),
        _ => return None,
    };
    let mut new: Vec<String> = match verb {
        "add" => [vec!["push".to_string()], target, vec!["--watch".to_string()]].concat(),
        "list" => vec!["push".into(), "--watching".into()],
        _ => [vec!["push".to_string(), "--unwatch".to_string()], target].concat(),
    };
    new.extend(more.iter().cloned());
    Some(new)
}

// ---------------------------------------------------------------- projects and tasks

/// cli.py's ProjectsClient: projects on /v1 as a person or agent (nodes don't read projects, so a
/// member's token, not the machine's).
struct Projects {
    core: Core,
    ws: std::cell::OnceCell<String>,
}

impl Projects {
    fn connect(token: Option<&str>, server: Option<&str>, command: &str) -> Result<Projects> {
        let from_env = |k: &str| config::env(k).map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty());
        let token = token
            .map(str::to_string)
            .filter(|t| !t.is_empty())
            .or_else(|| from_env("TOKEN"))
            .or_else(|| agent_toml().ok().and_then(|(_, t)| t.projects_token).filter(|t| !t.is_empty()));
        let Some(token) = token else {
            bail!(
                "pointman {command} needs a person's or agent's token: --token, $POINTMAN_TOKEN or agent.toml's \
                 projects_token (the machine's own token can't read projects)"
            )
        };
        let server = match server.map(str::to_string).filter(|s| !s.is_empty()).or_else(|| from_env("SERVER")) {
            Some(s) => s,
            None => setup()?.server,
        };
        Ok(Projects { core: Core::new(&server, &token)?, ws: std::cell::OnceCell::new() })
    }

    fn ws(&self) -> Result<&str> {
        if let Some(w) = self.ws.get() {
            return Ok(w);
        }
        let (status, me) = self.core.request("GET", "/v1/me", None, &[])?;
        if status != 200 {
            bail!("server: {}", plain(&me["message"]));
        }
        let Some(id) = me["workspaces"].get(0).and_then(|w| w["id"].as_str()) else {
            bail!("server: this token's member isn't in a workspace")
        };
        Ok(self.ws.get_or_init(|| id.to_string()))
    }

    /// A GET whose answer must be a 200.
    fn get(&self, path: &str) -> Result<Value> {
        let (status, out) = self.core.request("GET", path, None, &[])?;
        if status != 200 {
            bail!("server: {}", plain(&out["message"]));
        }
        Ok(out)
    }

    fn file_url(&self, key: &str) -> Result<String> {
        Ok(if key == WORKSPACE {
            format!("/v1/workspaces/{}/projects.toml", self.ws()?)
        } else {
            format!("/v1/workspaces/{}/projects/{}/toml", self.ws()?, api::part(key))
        })
    }
}

const WORKSPACE: &str = "workspace";

/// The first line of an exported file: which project (or the workspace) and revision it is, and
/// where the file's own text starts.
fn revision_line(text: &str) -> Option<(String, String, usize)> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^# (?:pointman|mb): ([A-Z][A-Z0-9]{1,9}|workspace) revision (\d+)\b.*\n?").expect("valid")
    });
    re.captures(text).map(|c| (c[1].to_string(), c[2].to_string(), c.get(0).unwrap().end()))
}

fn with_revision(key: &str, revision: &Value, text: &str) -> String {
    format!(
        "# pointman: {key} revision {} (pointman projects apply sends it back; keep this line)\n{text}",
        plain(revision)
    )
}

pub fn projects(a: ProjectsArgs) -> Result<()> {
    if a.action == "check" {
        // offline, on cairn's parser: Python's
        return super::python(&[vec!["projects".to_string(), "check".to_string()], a.files].concat());
    }
    let client = Projects::connect(a.token.as_deref(), a.server.as_deref(), "projects")?;
    match a.action.as_str() {
        "list" => {
            let q = api::query(&[("level", "project"), ("limit", "500")]);
            let out = client.get(&format!("/v1/workspaces/{}/items{q}", client.ws()?))?;
            for it in out["items"].as_array().into_iter().flatten() {
                println!("{:<8} {:<10} {}", plain(&it["ref"]), plain(&it["state"]), plain(&it["title"]));
            }
        }
        "export" => {
            let Some(key) = a.files.first() else { bail!("pointman projects export KEY [-o FILE]") };
            let key = if key.to_lowercase() == WORKSPACE { WORKSPACE.to_string() } else { key.to_uppercase() };
            let text = projects_export(&client, &key)?;
            match &a.output {
                Some(out) => {
                    std::fs::write(out, text)?;
                    println!("wrote {}", out.display());
                }
                None => print!("{text}"),
            }
        }
        _ => {
            let Some(file) = a.files.first() else { bail!("pointman projects apply FILE [--force]") };
            let path = Path::new(file);
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {file}"))?;
            let workspace = path.file_name().is_some_and(|n| n == "projects.toml");
            let (applied, summary) = projects_apply(&client, &text, workspace.then_some(WORKSPACE), a.force)?;
            if !a.no_write {
                std::fs::write(path, applied)?;
            }
            println!("{summary}");
        }
    }
    Ok(())
}

fn projects_export(client: &Projects, key: &str) -> Result<String> {
    let out = client.get(&client.file_url(key)?)?;
    let shown = if key == WORKSPACE { WORKSPACE.to_string() } else { plain(&out["project"]) };
    Ok(with_revision(&shown, &out["revision"], out["text"].as_str().unwrap_or("")))
}

/// cli.py's `projects_apply`: (the file as applied, with its new revision line; a summary). Problems
/// and conflicts fail with each listed, a file's lines counted as you see them, revision line
/// included. Core checks the file, on the parser Python's apply checked it with here first.
fn projects_apply(client: &Projects, text: &str, key: Option<&str>, force: bool) -> Result<(String, String)> {
    let head = revision_line(text);
    let body = head.as_ref().map(|h| &text[h.2..]).unwrap_or(text);
    let shift = if head.is_some() { 1 } else { 0 };
    let workspace = key == Some(WORKSPACE) || head.as_ref().is_some_and(|h| h.0 == WORKSPACE);
    let key = if workspace {
        WORKSPACE.to_string()
    } else if let Some(k) = key.map(str::to_string).or_else(|| project_key(body)) {
        if let Some(h) = head.as_ref().filter(|h| h.0 != k) {
            bail!("this file was exported from {}, not {k}", h.0);
        }
        k
    } else {
        // no key in capitals: the file can't apply, and core says what's wrong with it at any key
        head.as_ref().map(|h| h.0.clone()).unwrap_or_else(|| "XX".to_string())
    };
    let tag = head.as_ref().filter(|_| !force).map(|h| h.1.clone());
    let headers: Vec<(&str, &str)> = tag.as_deref().map(|t| vec![("If-Match", t)]).unwrap_or_default();
    let (status, out) = client.core.request("PUT", &client.file_url(&key)?, Some(&json!({"text": body})), &headers)?;
    if status == 422 {
        let probs: Vec<String> = out["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| {
                format!(
                    "line {}, column {}: {}",
                    p["line"].as_i64().unwrap_or(0) + shift,
                    plain(&p["column"]),
                    plain(&p["message"])
                )
            })
            .collect();
        if probs.is_empty() {
            bail!("server: {}", plain(&out["message"]));
        }
        bail!("{}", probs.join("\n"));
    }
    if status == 409 {
        let mut lines: Vec<String> = out["conflicts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                format!(
                    "{} {}: the file has {}, the board now has {} (was {})",
                    plain(&c["ref"]),
                    plain(&c["field"]),
                    py_repr(&c["file"]),
                    py_repr(&c["current"]),
                    py_repr(&c["base"])
                )
            })
            .collect();
        lines.push(format!(
            "Changed on the board since revision {}: export it again (pointman projects export {key}) and redo your \
             edit, or apply with --force to let the file win.",
            head.as_ref().map(|h| h.1.as_str()).unwrap_or("?")
        ));
        bail!("{}", lines.join("\n"));
    }
    if status != 200 && status != 201 {
        bail!("server: {}", plain(&out["message"]));
    }
    let summary = apply_summary(&key, &out);
    let shown = if workspace { WORKSPACE.to_string() } else { plain(&out["project"]) };
    Ok((with_revision(&shown, &out["revision"], out["text"].as_str().unwrap_or("")), summary))
}

/// The file's `[project]` key, when it has one in capitals.
fn project_key(body: &str) -> Option<String> {
    let t: toml::Table = toml::from_str(body).ok()?;
    let key = t.get("project")?.get("key")?.as_str()?;
    let ok = (2..=10).contains(&key.len())
        && key.starts_with(|c: char| c.is_ascii_uppercase())
        && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    ok.then(|| key.to_string())
}

/// "MB: 2 create, 1 update; new: MB-1 (projects), MB-2 (spec) (revision 3)": operations counted by
/// kind, in order of their names; new items in the order core made them.
fn apply_summary(key: &str, out: &Value) -> String {
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for o in out["operations"].as_array().into_iter().flatten() {
        *counts.entry(plain(&o["op"])).or_default() += 1;
    }
    let kinds: Vec<String> = counts.iter().map(|(op, n)| format!("{n} {op}")).collect();
    let mut made: Vec<(String, String)> = out["created"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(slug, r)| r.as_str().filter(|r| !r.is_empty()).map(|r| (slug.clone(), r.to_string())))
        .collect();
    // refs are numbered as core makes them, which is the order its answer lists them in
    let number = |r: &str| r.rsplit_once('-').and_then(|(_, n)| n.parse::<u64>().ok()).unwrap_or(u64::MAX);
    made.sort_by(|a, b| (number(&a.1), &a.1).cmp(&(number(&b.1), &b.1)));
    let made: Vec<String> = made.iter().map(|(slug, r)| format!("{r} ({slug})")).collect();
    format!(
        "{key}: {}{} (revision {})",
        if kinds.is_empty() { "nothing to change".to_string() } else { kinds.join(", ") },
        if made.is_empty() { String::new() } else { format!("; new: {}", made.join(", ")) },
        plain(&out["revision"])
    )
}

/// Python's repr of a JSON value, as the conflicts list prints them.
fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
            let mut out = String::from(q);
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == q => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push(q);
            out
        }
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => {
            let pairs: Vec<String> =
                o.iter().map(|(k, v)| format!("{}: {}", py_repr(&Value::String(k.clone())), py_repr(v))).collect();
            format!("{{{}}}", pairs.join(", "))
        }
    }
}

/// `pointman tasks search`: a number or ref as typed (286, MB-28), or words, best match first and
/// open ones first: the apps' task menu's search (GET /v1/.../items?q=).
pub fn tasks(a: TasksArgs) -> Result<()> {
    let client = Projects::connect(a.token.as_deref(), a.server.as_deref(), "tasks")?;
    let (q, limit) = (a.query.join(" "), a.limit.to_string());
    let project = a.project.as_ref().map(|p| p.to_uppercase());
    let mut params = vec![("q", q.as_str()), ("limit", limit.as_str())];
    if let Some(p) = &project {
        params.push(("project", p));
    }
    if !a.all {
        params.push(("open", "true"));
    }
    if a.mine {
        params.push(("mine", "true"));
    }
    let out = client.get(&format!("/v1/workspaces/{}/items{}", client.ws()?, api::query(&params)))?;
    let items = out["items"].as_array().cloned().unwrap_or_default();
    if a.json {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    if items.is_empty() {
        println!("no tasks match{}", if a.all { "" } else { " (--all looks in done ones too)" });
        return Ok(());
    }
    for it in &items {
        let owner = it["owner"].as_str().filter(|o| !o.is_empty()).map(|o| format!("@{o}")).unwrap_or("-".into());
        let r = it["ref"].as_str().filter(|r| !r.is_empty()).map(str::to_string).unwrap_or_else(|| plain(&it["id"]));
        println!("{r:<9} {:<12} {owner:<12} {}", plain(&it["state"]), plain(&it["title"]));
    }
    Ok(())
}

// ---------------------------------------------------------------- pair

/// `pointman pair`: a member token for a phone, and its QR code. Where core's data is on this machine
/// (--data, a server on localhost or .local, or no agent.toml), the Python `pointman` makes it there.
pub fn pair(a: PairArgs) -> Result<()> {
    let board = match (&a.data, super::board()) {
        (None, Ok(b)) if !local_host(&b.server) => b,
        _ => {
            let mut args = vec!["pair".to_string(), "--name".into(), a.name, "--port".into(), a.port.to_string()];
            for (flag, v) in [("--url", a.url), ("--data", a.data)] {
                if let Some(v) = v {
                    args.extend([flag.to_string(), v]);
                }
            }
            return super::python(&args);
        }
    };
    let url = a.url.map(|u| u.trim_end_matches('/').to_string()).unwrap_or_else(|| board.server.clone());
    let core = board.as_person()?;
    let (status, out) = core.request(
        "POST",
        "/v1/admin/tokens",
        Some(&json!({"name": a.name, "role": "member", "member": null})),
        &[],
    )?;
    if status >= 400 {
        bail!("server: {}", plain(&out["message"]));
    }
    let link = pairing_link(&url, out["token"].as_str().unwrap_or(""), Some(&a.name));
    println!("Scan with the iPhone camera (or in the app: Settings > Pair), server {url}\n");
    print!("{}", qr_text(&link)?);
    println!("\nlink: {link}");
    Ok(())
}

/// A server on this machine or its network, whose data the Python `pointman` reaches directly.
fn local_host(server: &str) -> bool {
    let rest = server.split_once("://").map(|(_, r)| r).unwrap_or(server);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    let host = host.to_lowercase();
    ["localhost", "127.0.0.1", "::1"].contains(&host.as_str()) || host.ends_with(".local")
}

fn pairing_link(url: &str, token: &str, name: Option<&str>) -> String {
    let link = format!("pointman://pair?url={}&token={}", api::part(url), api::part(token));
    match name {
        Some(n) => format!("{link}&name={}", api::part(n)),
        None => link,
    }
}

/// The QR code as Python's qrcode prints it (`QRCode(border=1).print_ascii(invert=True)`): two rows a
/// line, in half blocks.
fn qr_text(link: &str) -> Result<String> {
    let code = qrcode::QrCode::new(link.as_bytes()).context("making the QR code")?;
    let n = code.width() as i64;
    let border = 1i64;
    // (row, column): 1 for a dark module, and for the inverted border's far edges, as qrcode does
    let dark = |r: i64, c: i64| -> usize {
        if border > 0 && r.max(c) >= n + border {
            return 1;
        }
        if r.min(c) < 0 || r.max(c) >= n {
            return 0;
        }
        (code[(c as usize, r as usize)] == qrcode::Color::Dark) as usize
    };
    // cp437's 219, 220, 223 and 255, inverted
    let codes = ['█', '▄', '▀', '\u{a0}'];
    let mut out = String::new();
    let mut r = -border;
    while r < n + border {
        for c in -border..n + border {
            out.push(codes[dark(r, c) + (dark(r + 1, c) << 1)]);
        }
        out.push('\n');
        r += 2;
    }
    Ok(out)
}

// ---------------------------------------------------------------- channel

pub fn channel(a: ChannelArgs) -> Result<()> {
    channel::run(&a.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnmatch_as_python() {
        assert!(fnmatch(".git", ".*"));
        assert!(fnmatch("x.egg-info", "*.egg-info"));
        assert!(fnmatch("shots/raw/a.mov", "*/raw/*"));
        assert!(!fnmatch("shots/a.mov", "*/raw/*"));
        assert!(fnmatch("~lock", "~*"));
        assert!(fnmatch("a1", "a[0-9]"));
        assert!(!fnmatch("ab", "a[!b]"));
        assert!(fnmatch("a[", "a["));
        assert!(!fnmatch("README.md", "readme.md"));
    }

    fn cfg(ignore: &[&str], rules: Vec<(String, Option<Profile>)>) -> Setup {
        Setup {
            server: "http://h".into(),
            token: "t".into(),
            root: Some("/r".into()),
            name: "m".into(),
            ignore: ignore.iter().map(|s| s.to_string()).collect(),
            upload_parallel: 16,
            upload_part_mb: 8,
            min_free_gb: 10.0,
            blender: "b".into(),
            video: Profile::default(),
            rules,
        }
    }

    #[test]
    fn ignored_and_video_profiles_as_config_py() {
        let small = Profile { height: 720, bitrate: "2500k".into(), audio_bitrate: "160k".into() };
        let c = cfg(DEFAULT_IGNORE, vec![("*/raw/*".into(), Some(small.clone())), ("*".into(), None)]);
        assert!(c.ignored("proj/.cache/a.png"));
        assert!(c.ignored("proj/review-notes.md"));
        assert!(!c.ignored("proj/a.png"));
        assert_eq!(c.video_profile("proj/raw/a.mov"), small);
        assert_eq!(c.video_profile("proj/a.mov"), Profile::default());
        // the first matching rule decides, even without a video of its own
        let c = cfg(&[], vec![("*".into(), None), ("*/raw/*".into(), Some(small))]);
        assert_eq!(c.video_profile("proj/raw/a.mov"), Profile::default());
    }

    #[test]
    fn video_tables_over_their_base() {
        let base = profile(Some(&toml::from_str("height = 720\nbitrate = 3000000").unwrap()), &Profile::default());
        assert_eq!(base, Profile { height: 720, bitrate: "3000000".into(), audio_bitrate: "160k".into() });
        let rule = profile(Some(&toml::from_str("audio_bitrate = \"96k\"").unwrap()), &base);
        assert_eq!(rule, Profile { height: 720, bitrate: "3000000".into(), audio_bitrate: "96k".into() });
    }

    #[test]
    fn syncs_old_names_are_pushs() {
        let s = |v: &[&str]| sync_as_push(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(s(&["add", "renders", "--thread", "5"]).unwrap(), ["push", "renders", "--watch", "--thread", "5"]);
        assert_eq!(s(&["list"]).unwrap(), ["push", "--watching"]);
        assert_eq!(s(&["remove", "3"]).unwrap(), ["push", "--unwatch", "3"]);
        assert!(s(&[]).is_none());
        assert!(s(&["--help"]).is_none());
        let a = PushOnly::parse_from(["pointman push", "renders", "--watch", "--thread", "5", "--existing"]).a;
        assert_eq!((a.paths, a.watch, a.thread, a.existing), (vec!["renders".to_string()], true, Some(5), true));
    }

    #[test]
    fn revision_lines_old_and_new() {
        let (k, r, end) = revision_line("# pointman: MB revision 7 (keep)\n[project]\n").unwrap();
        assert_eq!((k.as_str(), r.as_str(), end), ("MB", "7", 33));
        assert_eq!(revision_line("# mb: workspace revision 2\nx").unwrap().0, "workspace");
        assert!(revision_line("[project]\n# pointman: MB revision 7\n").is_none());
        assert_eq!(
            with_revision("MB", &json!(8), "x\n"),
            "# pointman: MB revision 8 (pointman projects apply sends it back; keep this line)\nx\n"
        );
    }

    #[test]
    fn project_keys_from_the_file() {
        assert_eq!(project_key("[project]\nkey = \"MB\"\ntitle = \"x\"\n").as_deref(), Some("MB"));
        assert_eq!(project_key("project = { key = \"AB1\" }\n").as_deref(), Some("AB1"));
        assert!(project_key("[project]\nkey = \"mb\"\n").is_none());
        assert!(project_key("[project\n").is_none());
    }

    #[test]
    fn apply_summaries_as_python_prints_them() {
        let out = json!({
            "revision": 3,
            "operations": [{"op": "create"}, {"op": "update"}, {"op": "create"}],
            "created": {"projects": "MB-1", "core": "MB-3", "spec": "MB-2", "gone": null},
        });
        assert_eq!(
            apply_summary("MB", &out),
            "MB: 2 create, 1 update; new: MB-1 (projects), MB-2 (spec), MB-3 (core) (revision 3)"
        );
        let none = json!({"revision": 4, "operations": [], "created": {}});
        assert_eq!(apply_summary("workspace", &none), "workspace: nothing to change (revision 4)");
    }

    #[test]
    fn reprs_as_python() {
        assert_eq!(py_repr(&json!("Todo")), "'Todo'");
        assert_eq!(py_repr(&json!("it's")), "\"it's\"");
        assert_eq!(py_repr(&json!(null)), "None");
        assert_eq!(py_repr(&json!(["@a", 2, true])), "['@a', 2, True]");
        assert_eq!(py_repr(&json!("a\nb")), "'a\\nb'");
    }

    #[test]
    fn pairing_links_and_local_servers() {
        assert_eq!(
            pairing_link("https://b.example", "mbt_a/b", Some("my phone")),
            "pointman://pair?url=https%3A%2F%2Fb.example&token=mbt_a%2Fb&name=my%20phone"
        );
        assert!(local_host("http://localhost:8787"));
        assert!(local_host("http://studio.local:8787/"));
        assert!(local_host("http://[::1]:8787"));
        assert!(!local_host("https://board.pointman.ai"));
    }

    #[test]
    fn the_qr_code_is_half_blocks_with_a_border() {
        let text = qr_text("pointman://pair?url=x&token=y").unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let n = qrcode::QrCode::new(b"pointman://pair?url=x&token=y").unwrap().width();
        assert_eq!(lines.len(), (n + 2).div_ceil(2));
        assert!(lines.iter().all(|l| l.chars().count() == n + 2));
        // inverted: light is a full block, so the border's top line is full blocks over the first row
        assert!(lines[0].chars().all(|c| c == '█' || c == '▀'));
        assert!(lines.iter().all(|l| matches!(l.chars().next(), Some('█' | '▀'))));
    }

    #[test]
    fn py_g_settings() {
        assert_eq!(py_g(10.0), "10");
        assert_eq!(py_g(2.5), "2.5");
    }
}
