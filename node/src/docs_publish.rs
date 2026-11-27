//! Publishing the developer docs to Spacesheep (docs/dev/extensions.md, "Publishing the docs to
//! Spacesheep"; James, thread 868 [1922]) with its CLI, the way in Spacesheep prefers (James, thread 6914
//! [9834]): core's `docs.publish` job, on a node that has chosen to publish (agent.toml's `docs_repo`, a
//! checkout of the repo; off unless set, since it runs the repo's build.py here) and has uv and the CLI.
//! The Python node's agent/docs_publish.py, moved (MB-352).
//!
//! 1. A clone of the checkout (sharing its objects; the working tree others edit is never touched) at
//!    the commit the job names, or main.
//! 2. `docs/dev/tools/build.py` builds every page, linking each to its published URL (the ones core
//!    knows, then spaces.json, then where a new one will be published), and lists them (pages.json).
//! 3. Only pages whose HTML changed since core's last record are deployed to their spaces with
//!    `spacesheep deploy`, which stages and uploads each. It's signed in as this machine's Spacesheep
//!    account (`spacesheep login`: its key in ~/.config/spacesheep, or SPACESHEEP_KEY), which the node
//!    never reads.
//! 4. The job's result lists every page, changed or not, for core to keep.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::types::pointman::v1::{docs_publish_result, DocsPublishParams, DocsPublishResult};

pub const KIND: &str = "docs.publish";
/// One page's deploy's longest wait: staged, uploaded and deployed (and npx fetching the CLI first).
const DEPLOY_WAIT: Duration = Duration::from_secs(300);

pub struct Publisher {
    repo: PathBuf,
    uv: Option<PathBuf>,
    /// The Spacesheep CLI's command: `spacesheep` where it's installed, else `npx -y spacesheep@latest`.
    cli: Option<Vec<String>>,
}

/// One built page: pages.json's entry, and what the publish adds to it.
struct Page {
    entry: Map<String, Value>,
    name: String,
    path: PathBuf,
    sha: String,
    url: Option<String>,
    space: Option<String>,
}

impl Page {
    fn text(&self, key: &str) -> Option<&str> {
        self.entry.get(key).and_then(Value::as_str)
    }
}

/// The working folder, removed when the publish ends either way.
struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Publisher {
    pub fn new(repo: PathBuf) -> Publisher {
        Publisher { repo, uv: crate::config::find_uv(), cli: find_cli() }
    }

    /// Whether this node can publish them: the checkout is there, and uv and the CLI are installed.
    pub fn available(&self) -> bool {
        self.repo.join(".git").exists() && self.uv.is_some() && self.cli.is_some()
    }

    /// The job: (its message, its result: `{commit, pages, changed}`).
    pub async fn publish(&self, p: &DocsPublishParams) -> Result<(String, DocsPublishResult), String> {
        let known = &p.pages;
        let work = Work(scratch().map_err(|e| format!("a folder to build in: {e}"))?);
        let asked = Some(p.commit.as_str()).filter(|c| !c.is_empty()).unwrap_or("main");
        let commit = self.checkout(asked, &work.0.join("src")).await?;
        let mut built = self.build(&work.0, p).await?;
        // a page goes up again when it changed, or when core has it somewhere other than its home
        // (spaces.json's space for it), so its own space gets the newest version
        let changed: Vec<usize> = built
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                let k = known.get(&b.name);
                let k_sha = k.and_then(|k| k.sha.as_deref());
                let k_url = k.map(|k| k.url.as_str()).filter(|u| !u.is_empty());
                k_sha != Some(b.sha.as_str()) || k_url.or(b.url.as_deref()) != b.url.as_deref()
            })
            .map(|(i, _)| i)
            .collect();
        let short = &commit[..7.min(commit.len())];
        for i in &changed {
            let got = self.deploy(&built[*i], short).await?;
            let b = &mut built[*i];
            if let Some(url) = got.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                b.url = Some(url.to_string());
            }
            let uuid = ["uuid", "id", "space_id"]
                .iter()
                .find_map(|k| got.get(*k).and_then(Value::as_str).filter(|u| !u.is_empty()));
            if let Some(uuid) = uuid {
                b.space = Some(uuid.to_string());
            }
        }
        let names: Vec<&str> = changed.iter().map(|i| built[*i].name.as_str()).collect();
        let what = if names.is_empty() {
            format!("The docs at {short} haven't changed")
        } else {
            format!("Published {} of {} doc pages at {short}: {}", names.len(), built.len(), names.join(", "))
        };
        Ok((what, published(&commit, &built, &changed)))
    }

    async fn checkout(&self, commit: &str, dest: &Path) -> Result<String, String> {
        let repo = self.repo.to_string_lossy().into_owned();
        run(&["git", "-C", &repo, "fetch", "-q", "origin"], None, Duration::from_secs(300)).await?;
        let commit = if commit.len() == 40 && commit.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
            commit.to_string()
        } else {
            run(&["git", "-C", &repo, "rev-parse", "origin/main"], None, Duration::from_secs(60))
                .await?
                .trim()
                .to_string()
        };
        let dest_s = dest.to_string_lossy().into_owned();
        run(&["git", "clone", "-q", "--shared", "--no-checkout", &repo, &dest_s], None, Duration::from_secs(300))
            .await?;
        run(&["git", "-C", &dest_s, "checkout", "-q", &commit], None, Duration::from_secs(300)).await?;
        Ok(commit)
    }

    async fn build(&self, work: &Path, p: &DocsPublishParams) -> Result<Vec<Page>, String> {
        let src = work.join("src");
        let spaces: Value = std::fs::read_to_string(src.join("docs/dev/tools/spaces.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        // where each page lives: where core last had it published, except that spaces.json, the repo's
        // own list of the pages' spaces, is the home of the pages it names
        let mut urls = Map::new();
        let mut add = |name: &str, url: Option<&str>, space: Value| {
            if let Some(url) = url.filter(|u| !u.is_empty()) {
                urls.insert(name.to_string(), json!({"url": url, "space": space}));
            }
        };
        for (n, v) in &p.pages {
            add(n, Some(v.url.as_str()), json!(v.space));
        }
        for (n, v) in spaces.as_object().into_iter().flatten() {
            if v.is_object() {
                add(n, v.get("url").and_then(Value::as_str), v.get("space").cloned().unwrap_or(Value::Null));
            }
        }
        let urls_file = work.join("urls.json");
        std::fs::write(&urls_file, Value::Object(urls.clone()).to_string()).map_err(|e| format!("urls.json: {e}"))?;
        let prefix = prefix(&urls);
        let out = work.join("out");
        let uv = self.uv.as_ref().ok_or("this node hasn't its uv, so the docs can't be built")?;
        let (uv, urls_s, out_s) = (
            uv.to_string_lossy().into_owned(),
            urls_file.to_string_lossy().into_owned(),
            out.to_string_lossy().into_owned(),
        );
        let mut argv = vec![
            uv.as_str(),
            "run",
            "-q",
            "--with",
            "markdown",
            "python",
            "docs/dev/tools/build.py",
            "--urls",
            &urls_s,
            "--out",
            &out_s,
        ];
        if !prefix.is_empty() {
            argv.extend(["--prefix", prefix.as_str()]);
        }
        run(&argv, Some(&src), Duration::from_secs(600)).await?;
        let listing: Value = match std::fs::read_to_string(out.join("pages.json")) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("pages.json: {e}"))?,
            Err(_) => {
                return Err(
                    "this commit's build.py doesn't list its pages (pages.json): it's older than publishing".into()
                )
            }
        };
        let mut built = vec![];
        for p in listing.as_array().into_iter().flatten() {
            let Some(entry) = p.as_object().cloned() else { continue };
            let name = entry.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            if name.is_empty() || name.contains('/') || name.contains("..") {
                return Err(format!("pages.json names a page {name:?}"));
            }
            let path = out.join(&name).join("index.html");
            let data = std::fs::read(&path).map_err(|e| format!("{name}'s page: {e}"))?;
            let home = urls.get(&name);
            let url = home
                .and_then(|h| h.get("url"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| (!prefix.is_empty()).then(|| format!("{prefix}{name}")));
            let space = home.and_then(|h| h.get("space")).and_then(Value::as_str).map(str::to_string);
            built.push(Page { entry, name, path, sha: format!("{:x}", Sha256::digest(&data)), url, space });
        }
        Ok(built)
    }

    /// A new version of the page's own space (its uuid; a deploy without one makes another space, with
    /// a suffixed slug), or a new space at the slug a page not published yet will have. Its title,
    /// emoji and line go with it either way, and the CLI leaves no `.spacesheep.json` beside it.
    async fn deploy(&self, page: &Page, short: &str) -> Result<Value, String> {
        let mut args: Vec<String> = vec![
            "deploy".into(),
            page.path.to_string_lossy().into_owned(),
            "--title".into(),
            page.text("title").unwrap_or(&page.name).into(),
            "--emoji".into(),
            page.text("emoji").filter(|e| !e.is_empty()).unwrap_or("📄").into(),
        ];
        if let Some(line) = page.text("description").filter(|d| !d.is_empty()) {
            args.extend(["--description".into(), line.into()]);
        }
        match &page.space {
            Some(space) => args.extend(["--space".into(), space.clone()]),
            None => {
                let slug = match page.url.as_deref().filter(|u| !u.is_empty()) {
                    Some(url) => url.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string(),
                    None => format!("message-board-{}", page.name),
                };
                args.extend(["--new".into(), "--slug".into(), slug]);
            }
        }
        args.extend(["-m".into(), short.into(), "--no-manifest".into(), "--json".into()]);
        self.cli(&args, DEPLOY_WAIT).await
    }

    /// One CLI command's JSON answer (`--json`), or why it failed. The CLI isn't the repo's code, but it
    /// comes from npm, so it gets no token from the node's environment either; SPACESHEEP_KEY, where
    /// that's how this machine is signed in, stays. Its own folder goes first on the PATH, for npx's
    /// `node` beside it.
    async fn cli(&self, args: &[String], wait: Duration) -> Result<Value, String> {
        let cli = self.cli.as_ref().ok_or("the Spacesheep CLI isn't on this machine (spacesheep, or npx)")?;
        let verb = args.first().map(String::as_str).unwrap_or("");
        let mut c = tokio::process::Command::new(&cli[0]);
        c.args(&cli[1..]).args(args).env("SPACESHEEP_QUIET", "1").stdin(Stdio::null()).kill_on_drop(true);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().ends_with("TOKEN") {
                c.env_remove(k);
            }
        }
        if let Some(dir) = Path::new(&cli[0]).parent().filter(|d| !d.as_os_str().is_empty()) {
            let rest = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>());
            if let Ok(path) = std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(rest.unwrap_or_default())) {
                c.env("PATH", path);
            }
        }
        // started again while Linux says it's "Text file busy" (harnesses::start_async; MB-580)
        let output = async {
            crate::harnesses::start_async(c.stdout(Stdio::piped()).stderr(Stdio::piped())).await?.wait_with_output().await
        };
        let out = match tokio::time::timeout(wait, output).await {
            Err(_) => return Err(format!("spacesheep {verb} took over {} s", wait.as_secs())),
            Ok(Err(e)) => return Err(format!("spacesheep {verb}: {e}")),
            Ok(Ok(o)) => o,
        };
        if out.status.code() == Some(3) {
            return Err("this machine isn't signed in to Spacesheep: run `npx -y spacesheep@latest login` on it".into());
        }
        if !out.status.success() {
            let text =
                String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).into_owned();
            let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            let tail = lines[lines.len().saturating_sub(3)..].join(" | ");
            return Err(format!("spacesheep {verb} failed: {}", tail.trim_start_matches("✗ ")));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(text.trim()).map_err(|_| {
            format!(
                "spacesheep {verb} answered something unexpected: {}",
                text.trim().chars().take(200).collect::<String>()
            )
        })
    }
}

/// The Spacesheep CLI: `spacesheep` where it's installed, else npx fetches it.
fn find_cli() -> Option<Vec<String>> {
    let home = crate::config::home();
    let find = |name| crate::health::common::find_cli(name, &home).map(|p| p.to_string_lossy().into_owned());
    match find("spacesheep") {
        Some(own) => Some(vec![own]),
        None => find("npx").map(|npx| vec![npx, "-y".into(), "spacesheep@latest".into()]),
    }
}

/// Where a page not published yet will be: the index's URL with the page's name for `docs`
/// (https://spacesheep.dev/@james/message-board-docs -> …/@james/message-board-).
/// The job's result: every page built, and those that went up.
fn published(commit: &str, built: &[Page], changed: &[usize]) -> DocsPublishResult {
    // a page's title and source as pages.json has them (null when it hasn't)
    let free = |b: &Page, k: &str| -> Option<buffa_types::google::protobuf::Value> {
        serde_json::from_value(b.entry.get(k).cloned().unwrap_or(Value::Null)).ok()
    };
    let pages = built
        .iter()
        .map(|b| docs_publish_result::Page {
            name: b.name.clone(),
            title: free(b, "title").into(),
            source: free(b, "source").into(),
            url: b.url.clone(),
            space: b.space.clone(),
            sha: b.sha.clone(),
            ..Default::default()
        })
        .collect();
    let changed = changed.iter().map(|i| built[*i].name.clone()).collect();
    DocsPublishResult { commit: commit.into(), pages, changed, ..Default::default() }
}

fn prefix(urls: &Map<String, Value>) -> String {
    let index = urls.get("index").and_then(|i| i.get("url")).and_then(Value::as_str).unwrap_or("");
    match index.strip_suffix("docs") {
        Some(p) if index.ends_with("-docs") => p.to_string(),
        _ => String::new(),
    }
}

fn scratch() -> std::io::Result<PathBuf> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("mb-docs-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// A program's output, or why it failed: its last three lines. One run in the clone (the build) runs
/// the repo's own code, so it never gets a token from the node's environment; git keeps it all.
async fn run(argv: &[&str], cwd: Option<&Path>, timeout: Duration) -> Result<String, String> {
    let mut c = tokio::process::Command::new(argv[0]);
    c.args(&argv[1..]).stdin(Stdio::null()).kill_on_drop(true);
    if let Some(d) = cwd {
        c.current_dir(d);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().ends_with("TOKEN") {
                c.env_remove(k);
            }
        }
    }
    // started again while Linux says it's "Text file busy" (harnesses::start_async; MB-580)
    let output = async {
        crate::harnesses::start_async(c.stdout(Stdio::piped()).stderr(Stdio::piped())).await?.wait_with_output().await
    };
    let out = match tokio::time::timeout(timeout, output).await {
        Err(_) => return Err(format!("{} failed: it took over {} s", argv[0], timeout.as_secs())),
        Ok(Err(e)) => return Err(format!("{} failed: {e}", argv[0])),
        Ok(Ok(o)) => o,
    };
    if !out.status.success() {
        let text = if out.stderr.is_empty() { &out.stdout } else { &out.stderr };
        let text = String::from_utf8_lossy(text);
        let lines: Vec<&str> = text.trim().lines().collect();
        let tail = lines[lines.len().saturating_sub(3)..].join(" | ");
        return Err(format!("{} failed: {tail}", argv[..3.min(argv.len())].join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    /// The CLI, stood in for (tests/fixtures/spacesheep.py).
    const SHEEP: &str = include_str!("../tests/fixtures/spacesheep.py");

    /// A folder with the stand-in CLI in it, as `spacesheep`.
    fn sheep(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mbn-docs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("spacesheep"), SHEEP).unwrap();
        std::fs::set_permissions(dir.join("spacesheep"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        dir
    }

    fn calls(dir: &Path) -> Vec<Vec<String>> {
        std::fs::read_to_string(dir.join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .map(|c| c["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect())
            .collect()
    }

    fn page(dir: &Path, name: &str, html: &str, url: Option<&str>, space: Option<&str>) -> Page {
        let path = dir.join(name).join("index.html");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, html).unwrap();
        Page {
            entry: json!({"name": name, "title": format!("{name} page"), "emoji": "📋", "description": ""})
                .as_object()
                .cloned()
                .unwrap(),
            name: name.into(),
            path,
            sha: format!("{:x}", Sha256::digest(html.as_bytes())),
            url: url.map(str::to_string),
            space: space.map(str::to_string),
        }
    }

    fn publisher(dir: &Path) -> Publisher {
        Publisher { repo: dir.into(), uv: None, cli: Some(vec![dir.join("spacesheep").to_string_lossy().into()]) }
    }

    #[tokio::test]
    async fn pages_are_deployed_into_their_own_spaces_with_the_cli() {
        let dir = sheep("deploy");
        let p = publisher(&dir);
        let index =
            page(&dir, "index", "<h1>Docs</h1>", Some("https://spacesheep.dev/@james/message-board-docs"), Some("u-1"));
        let cli = page(&dir, "cli", "<h1>CLI</h1>", Some("https://spacesheep.dev/@james/message-board-cli"), None);
        let new = page(&dir, "new", "<h1>New</h1>", None, None);

        // a page with a space gets a new version of it; one without, a new space at its slug
        let got = p.deploy(&index, "abc1234").await.unwrap();
        assert_eq!(got["uuid"], "u-1");
        let got = p.deploy(&cli, "abc1234").await.unwrap();
        assert_eq!(
            (got["uuid"].as_str(), got["url"].as_str()),
            (Some("u-message-board-cli"), Some("https://spacesheep.dev/@james/message-board-cli"))
        );
        p.deploy(&new, "abc1234").await.unwrap();
        let made = calls(&dir);
        let file = |pg: &Page| pg.path.to_string_lossy().into_owned();
        assert_eq!(
            made[0],
            [
                "deploy",
                &file(&index),
                "--title",
                "index page",
                "--emoji",
                "📋",
                "--space",
                "u-1",
                "-m",
                "abc1234",
                "--no-manifest",
                "--json"
            ]
        );
        assert_eq!(
            made[1],
            [
                "deploy",
                &file(&cli),
                "--title",
                "cli page",
                "--emoji",
                "📋",
                "--new",
                "--slug",
                "message-board-cli",
                "-m",
                "abc1234",
                "--no-manifest",
                "--json"
            ]
        );
        assert_eq!(made[2][7..9], ["--slug", "message-board-new"]);
        // no .spacesheep.json left beside a page, and its logging off
        assert!(!dir.join("cli/.spacesheep.json").exists());
        let raw = std::fs::read_to_string(dir.join("calls.jsonl")).unwrap();
        assert!(raw.lines().all(|l| serde_json::from_str::<Value>(l).unwrap()["quiet"] == "1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_machine_not_signed_in_or_a_refusal_stops_it_saying_so() {
        let dir = sheep("refused");
        let p = publisher(&dir);
        let index = page(&dir, "index", "<h1>Docs</h1>", None, Some("u-1"));
        std::fs::write(dir.join("signed_out"), "").unwrap();
        let e = p.deploy(&index, "abc1234").await.unwrap_err();
        assert_eq!(e, "this machine isn't signed in to Spacesheep: run `npx -y spacesheep@latest login` on it");
        std::fs::remove_file(dir.join("signed_out")).unwrap();
        std::fs::write(dir.join("refuse"), "").unwrap();
        let e = p.deploy(&index, "abc1234").await.unwrap_err();
        assert_eq!(e, "spacesheep deploy failed: deploy refused — rate_limited: too many deploys today");
        // no CLI here at all
        let none = Publisher { repo: dir.clone(), uv: None, cli: None };
        let e = none.deploy(&index, "abc1234").await.unwrap_err();
        assert!(e.starts_with("the Spacesheep CLI isn't on this machine"), "{e}");
        assert!(!none.available());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// core's job as the fixture has it: its pages read through DocsPublishParams, and the result as
    /// DocsPublishResult.
    #[test]
    fn the_fixtures_job() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/jobs/docs.publish.json");
        let job: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let p: DocsPublishParams = crate::jobparams::params(&crate::jobs::fixture_params("docs.publish")).unwrap();
        assert_eq!((p.repo.as_str(), p.commit.as_str(), p.person.name.as_str()), ("pointman-ai/pointman", "main", "james"));
        let (types, stream) = (&p.pages["types"], &p.pages["stream"]);
        assert_eq!((types.space.as_deref(), types.sha.as_ref().map(String::len)), (Some("5c1e9f0a"), Some(64)));
        assert_eq!((stream.url.as_str(), stream.space.as_deref()), ("https://spacesheep.dev/@james/stream", None));
        let r = &job["result"]["pages"][0];
        let built = Page {
            entry: json!({"name": "types", "title": r["title"], "source": r["source"]}).as_object().cloned().unwrap(),
            name: "types".into(),
            path: PathBuf::new(),
            sha: r["sha"].as_str().unwrap().into(),
            url: r["url"].as_str().map(str::to_string),
            space: r["space"].as_str().map(str::to_string),
        };
        let commit = job["result"]["commit"].as_str().unwrap();
        assert_eq!(crate::jobparams::value(&published(commit, &[built], &[0])), job["result"]);
    }

    #[test]
    fn new_pages_go_beside_the_index() {
        let urls = |u: &str| json!({"index": {"url": u}}).as_object().cloned().unwrap();
        assert_eq!(
            prefix(&urls("https://spacesheep.dev/@james/message-board-docs")),
            "https://spacesheep.dev/@james/message-board-"
        );
        assert_eq!(prefix(&urls("https://spacesheep.dev/@james/docs")), "");
        assert_eq!(prefix(&Map::new()), "");
    }
}
