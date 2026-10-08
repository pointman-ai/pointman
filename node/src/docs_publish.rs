//! Publishing the developer docs through Spacesheep (docs/dev/extensions.md, "Publishing the docs
//! through Spacesheep"; James, thread 868 [1922]): core's `docs.publish` job, on a node that runs the
//! Spacesheep extension and has chosen to publish (agent.toml's `docs_repo`, a checkout of the repo; off
//! unless set, since it runs the repo's build.py here). The Python node's agent/docs_publish.py, moved
//! (MB-352).
//!
//! 1. A clone of the checkout (sharing its objects; the working tree others edit is never touched) at
//!    the commit the job names, or main.
//! 2. `docs/dev/tools/build.py` builds every page, linking each to its published URL (the ones core
//!    knows, then spaces.json, then where a new one will be published), and lists them (pages.json).
//! 3. Only pages whose HTML changed since core's last record are staged, uploaded and deployed to
//!    their spaces, as the person the job names (the owner), with their Spacesheep sign-in: the
//!    extension holds it, and this never sees a token.
//! 4. The job's result lists every page, changed or not, for core to keep.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub const KIND: &str = "docs.publish";
/// A Spacesheep tool call's longest wait (CALL_SECONDS).
pub const CALL_WAIT: Duration = Duration::from_secs(300);
const UV: &[&str] = &["~/.local/bin/uv", "/opt/homebrew/bin/uv", "/usr/local/bin/uv", "/run/current-system/sw/bin/uv"];

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Spacesheep's MCP tools, called as a person (its extension, through the node).
pub trait Tools: Send + Sync {
    fn call_tool<'a>(
        &'a self,
        person: &'a str,
        name: &'a str,
        arguments: Value,
    ) -> BoxFuture<'a, Result<Value, String>>;
}

pub struct Publisher {
    repo: PathBuf,
    uv: Option<PathBuf>,
    /// uploads to `http://` too (tests' stand-in for Spacesheep); else only `https://`
    plain_http: bool,
}

/// One built page: pages.json's entry, and what the publish adds to it.
struct Page {
    entry: Map<String, Value>,
    name: String,
    path: PathBuf,
    size: u64,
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
        Publisher { repo, uv: find_uv(), plain_http: false }
    }

    /// Whether this node can publish them: the checkout is there and uv is installed.
    pub fn available(&self) -> bool {
        self.repo.join(".git").exists() && self.uv.is_some()
    }

    /// The job: (its message, its result: `{commit, pages, changed}`).
    pub async fn publish(&self, params: &Value, tools: &dyn Tools) -> Result<(String, Value), String> {
        let person = params.get("person").and_then(Value::as_str).unwrap_or("");
        if person.is_empty() {
            return Err("no one to publish as".into());
        }
        let known = params.get("pages").and_then(Value::as_object).cloned().unwrap_or_default();
        let work = Work(scratch().map_err(|e| format!("a folder to build in: {e}"))?);
        let asked = params.get("commit").and_then(Value::as_str).filter(|c| !c.is_empty()).unwrap_or("main");
        let commit = self.checkout(asked, &work.0.join("src")).await?;
        let mut built = self.build(&work.0, &known).await?;
        // a page goes up again when it changed, or when core has it somewhere other than its home
        // (spaces.json's space for it), so its own space gets the newest version
        let changed: Vec<usize> = built
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                let k = known.get(&b.name);
                let k_sha = k.and_then(|k| k.get("sha")).and_then(Value::as_str);
                let k_url = k.and_then(|k| k.get("url")).and_then(Value::as_str).filter(|u| !u.is_empty());
                k_sha != Some(b.sha.as_str()) || k_url.or(b.url.as_deref()) != b.url.as_deref()
            })
            .map(|(i, _)| i)
            .collect();
        let short = &commit[..7.min(commit.len())];
        if !changed.is_empty() {
            let pages: Vec<&Page> = changed.iter().map(|i| &built[*i]).collect();
            let staged = self.stage(tools, person, &pages, &format!("Message Board docs at {short}")).await?;
            for i in &changed {
                let got = deploy(tools, person, &built[*i], &staged[&built[*i].sha], short).await?;
                let b = &mut built[*i];
                if let Some(url) = got.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                    b.url = Some(url.to_string());
                }
                if let Some(uuid) = got.get("uuid").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                    b.space = Some(uuid.to_string());
                }
            }
        }
        let pages: Vec<Value> = built
            .iter()
            .map(|b| {
                json!({"name": b.name, "title": b.entry.get("title"), "source": b.entry.get("source"),
                       "url": b.url, "space": b.space, "sha": b.sha})
            })
            .collect();
        let names: Vec<&str> = changed.iter().map(|i| built[*i].name.as_str()).collect();
        let what = if names.is_empty() {
            format!("The docs at {short} haven't changed")
        } else {
            format!("Published {} of {} doc pages at {short}: {}", names.len(), built.len(), names.join(", "))
        };
        Ok((what, json!({"commit": commit, "pages": pages, "changed": names})))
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

    async fn build(&self, work: &Path, known: &Map<String, Value>) -> Result<Vec<Page>, String> {
        let src = work.join("src");
        let spaces: Value = std::fs::read_to_string(src.join("docs/dev/tools/spaces.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        // where each page lives: where core last had it published, except that spaces.json, the repo's
        // own list of the pages' spaces, is the home of the pages it names
        let mut urls = Map::new();
        let mut add = |name: &str, v: &Value| {
            if let Some(url) = v.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                urls.insert(
                    name.to_string(),
                    json!({"url": url, "space": v.get("space").cloned().unwrap_or(Value::Null)}),
                );
            }
        };
        for (n, v) in known {
            add(n, v);
        }
        for (n, v) in spaces.as_object().into_iter().flatten() {
            if v.is_object() {
                add(n, v);
            }
        }
        let urls_file = work.join("urls.json");
        std::fs::write(&urls_file, Value::Object(urls.clone()).to_string()).map_err(|e| format!("urls.json: {e}"))?;
        let prefix = prefix(&urls);
        let out = work.join("out");
        let uv = self.uv.as_ref().ok_or("uv isn't installed on this machine, so the docs can't be built")?;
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
            built.push(Page {
                entry,
                name,
                path,
                size: data.len() as u64,
                sha: format!("{:x}", Sha256::digest(&data)),
                url,
                space,
            });
        }
        Ok(built)
    }

    /// Each page's HTML staged on Spacesheep: {its sha256: the staged sha deploy takes}.
    async fn stage(
        &self,
        tools: &dyn Tools,
        person: &str,
        pages: &[&Page],
        title: &str,
    ) -> Result<HashMap<String, String>, String> {
        let files: Vec<Value> =
            pages.iter().map(|b| json!({"path": "index.html", "sha": &b.sha[..12], "size": b.size})).collect();
        let got = tool(tools, person, "stage_begin", json!({"title": title, "files": files})).await?;
        let upload = got.get("upload_url").and_then(Value::as_str).unwrap_or("");
        if !(upload.starts_with("https://") || self.plain_http && upload.starts_with("http://")) {
            return Err("Spacesheep gave nowhere to upload the pages".into());
        }
        let already: HashSet<&str> = got
            .get("already_staged")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut staged = HashMap::new();
        let mut client = None;
        for b in pages {
            let short = &b.sha[..12];
            if already.contains(short) {
                staged.insert(b.sha.clone(), short.to_string());
                continue;
            }
            let client = match &client {
                Some(c) => c,
                None => client.insert(http_client()?),
            };
            let data = std::fs::read(&b.path).map_err(|e| format!("{}'s page: {e}", b.name))?;
            let r = client
                .put(upload)
                .query(&[("path", "index.html")])
                .body(data)
                .timeout(Duration::from_secs(120))
                .send()
                .await
                .map_err(|e| format!("uploading {}'s page: {e}", b.name))?;
            if r.status().as_u16() >= 300 {
                return Err(format!("Spacesheep didn't take {}'s page ({})", b.name, r.status().as_u16()));
            }
            let answer: Value =
                r.bytes().await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
            let sha = answer.get("sha").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(short);
            staged.insert(b.sha.clone(), sha.to_string());
        }
        Ok(staged)
    }
}

/// A new version of the page's own space (its uuid; deploy without one makes another space, with a
/// suffixed slug), or a new space at the slug a page not published yet will have.
async fn deploy(tools: &dyn Tools, person: &str, page: &Page, staged: &str, short: &str) -> Result<Value, String> {
    let mut args = json!({
        "title": page.text("title").unwrap_or(&page.name),
        "emoji": page.text("emoji").filter(|e| !e.is_empty()).unwrap_or("📄"),
        "description": page.text("description").unwrap_or(""),
        "files": [{"path": "index.html", "staged_sha": staged}],
        "version_name": short,
    });
    match &page.space {
        Some(space) => args["uuid"] = json!(space),
        None => {
            let slug = match page.url.as_deref().filter(|u| !u.is_empty()) {
                Some(url) => url.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string(),
                None => format!("message-board-{}", page.name),
            };
            args["slug"] = json!(slug);
        }
    }
    tool(tools, person, "deploy", args).await
}

/// One of Spacesheep's tools: its text answer, as JSON.
async fn tool(tools: &dyn Tools, person: &str, name: &str, arguments: Value) -> Result<Value, String> {
    let result = tools.call_tool(person, name, arguments).await?;
    let text: String = result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect();
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        let shown: String = text.chars().take(300).collect();
        return Err(format!("Spacesheep's {name}: {}", if shown.is_empty() { "failed".into() } else { shown }));
    }
    if text.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).map_err(|_| {
        format!("Spacesheep's {name} answered something unexpected: {}", text.chars().take(200).collect::<String>())
    })
}

/// Where a page not published yet will be: the index's URL with the page's name for `docs`
/// (https://spacesheep.dev/@james/message-board-docs -> …/@james/message-board-).
fn prefix(urls: &Map<String, Value>) -> String {
    let index = urls.get("index").and_then(|i| i.get("url")).and_then(Value::as_str).unwrap_or("");
    match index.strip_suffix("docs") {
        Some(p) if index.ends_with("-docs") => p.to_string(),
        _ => String::new(),
    }
}

/// uv: on the PATH, else where installers put it (a node under launchd has a short PATH).
fn find_uv() -> Option<PathBuf> {
    let on_path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join("uv")).find(|u| u.is_file()))
        .unwrap_or_default();
    on_path.or_else(|| UV.iter().map(|p| crate::config::expand(Path::new(p))).find(|p| p.is_file()))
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
    let out = match tokio::time::timeout(timeout, c.output()).await {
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

/// HTTPS on the node's TLS config (the system's roots), as files.rs's uploads.
fn http_client() -> Result<reqwest::Client, String> {
    let tls = crate::stream::tls_config().map_err(|e| format!("{e:#}"))?;
    reqwest::Client::builder()
        .use_preconfigured_tls(Arc::unwrap_or_clone(tls))
        .connect_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("an HTTPS client: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Spacesheep's tools as the docs use them, each call kept.
    struct Sheep {
        upload: String,
        calls: Mutex<Vec<(String, String, Value)>>,
        signed_in: bool,
    }

    impl Tools for Sheep {
        fn call_tool<'a>(
            &'a self,
            person: &'a str,
            name: &'a str,
            args: Value,
        ) -> BoxFuture<'a, Result<Value, String>> {
            Box::pin(async move {
                self.calls.lock().unwrap().push((person.into(), name.into(), args.clone()));
                if !self.signed_in {
                    return Ok(json!({"content": [{"type": "text", "text": "james hasn't signed in to Spacesheep"}],
                                     "isError": true}));
                }
                let out = match name {
                    "stage_begin" => json!({"upload_url": self.upload, "already_staged": []}),
                    _ => {
                        json!({"uuid": args.get("uuid").cloned().unwrap_or_else(|| json!(format!("u-{}", args["slug"].as_str().unwrap()))),
                                "url": "https://spacesheep.dev/@james/x"})
                    }
                };
                Ok(json!({"content": [{"type": "text", "text": out.to_string()}]}))
            })
        }
    }

    /// What the upload server got: each PUT's target and body.
    type Uploads = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    /// A plain HTTP server that takes PUTs and answers each with its body's sha, keeping what it got.
    async fn upload_server() -> (String, Uploads) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let got: Uploads = Arc::default();
        let kept = got.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                let kept = kept.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    let (head_end, length) = loop {
                        let n = s.read(&mut chunk).await.unwrap();
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                            let len = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                                .unwrap_or(0usize);
                            break (i + 4, len);
                        }
                    };
                    while buf.len() < head_end + length {
                        let n = s.read(&mut chunk).await.unwrap();
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let target = String::from_utf8_lossy(&buf[..head_end]).split(' ').nth(1).unwrap().to_string();
                    let body = buf[head_end..head_end + length].to_vec();
                    let sha = format!("{:x}", Sha256::digest(&body))[..12].to_string();
                    kept.lock().unwrap().push((target, body));
                    let answer = json!({"path": "index.html", "sha": sha}).to_string();
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                    s.write_all(reply.as_bytes()).await.unwrap();
                });
            }
        });
        (format!("http://{addr}/stage/private/tok"), got)
    }

    fn page(dir: &Path, name: &str, html: &str, url: Option<&str>, space: Option<&str>) -> Page {
        let path = dir.join(format!("{name}.html"));
        std::fs::write(&path, html).unwrap();
        Page {
            entry: json!({"name": name, "title": format!("{name} page"), "emoji": "📋"}).as_object().cloned().unwrap(),
            name: name.into(),
            path,
            size: html.len() as u64,
            sha: format!("{:x}", Sha256::digest(html.as_bytes())),
            url: url.map(str::to_string),
            space: space.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn pages_are_uploaded_staged_and_deployed_into_their_own_spaces() {
        let dir = std::env::temp_dir().join(format!("mbn-docs-unit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (upload, got) = upload_server().await;
        let sheep = Sheep { upload: upload.clone(), calls: Mutex::default(), signed_in: true };
        let index =
            page(&dir, "index", "<h1>Docs</h1>", Some("https://spacesheep.dev/@james/message-board-docs"), Some("u-1"));
        let cli = page(&dir, "cli", "<h1>CLI</h1>", Some("https://spacesheep.dev/@james/message-board-cli"), None);
        let p = Publisher { repo: dir.clone(), uv: None, plain_http: true };
        let staged = p.stage(&sheep, "james", &[&index, &cli], "Message Board docs at abc1234").await.unwrap();
        let uploads = got.lock().unwrap().clone();
        assert_eq!(uploads.len(), 2);
        assert_eq!(uploads[0].0, "/stage/private/tok?path=index.html");
        assert_eq!(uploads[0].1, b"<h1>Docs</h1>");
        assert_eq!(staged[&index.sha], index.sha[..12]);
        let calls = sheep.calls.lock().unwrap().clone();
        assert_eq!(calls[0].1, "stage_begin");
        assert_eq!(calls[0].2["files"][1], json!({"path": "index.html", "sha": &cli.sha[..12], "size": 12}));

        // a page with a space gets a new version of it; one without, a new space at its slug
        deploy(&sheep, "james", &index, "s1", "abc1234").await.unwrap();
        deploy(&sheep, "james", &cli, "s2", "abc1234").await.unwrap();
        let calls = sheep.calls.lock().unwrap().clone();
        let (a, b) = (&calls[1].2, &calls[2].2);
        assert_eq!((a["uuid"].as_str(), a.get("slug")), (Some("u-1"), None));
        assert_eq!((a["emoji"].as_str(), a["version_name"].as_str()), (Some("📋"), Some("abc1234")));
        assert_eq!(a["files"], json!([{"path": "index.html", "staged_sha": "s1"}]));
        assert_eq!((b["slug"].as_str(), b.get("uuid")), (Some("message-board-cli"), None));

        // only https, but for tests
        let strict = Publisher { repo: dir.clone(), uv: None, plain_http: false };
        let e = strict.stage(&sheep, "james", &[&index], "t").await.unwrap_err();
        assert!(e.contains("nowhere to upload"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_person_not_signed_in_stops_it_saying_so() {
        let sheep = Sheep { upload: String::new(), calls: Mutex::default(), signed_in: false };
        let e = tool(&sheep, "james", "stage_begin", json!({})).await.unwrap_err();
        assert_eq!(e, "Spacesheep's stage_begin: james hasn't signed in to Spacesheep");
    }

    #[tokio::test]
    async fn no_one_to_publish_as() {
        let sheep = Sheep { upload: String::new(), calls: Mutex::default(), signed_in: true };
        let p = Publisher { repo: PathBuf::from("/nope"), uv: None, plain_http: false };
        assert!(!p.available());
        let e = p.publish(&json!({"commit": "main"}), &sheep).await.unwrap_err();
        assert_eq!(e, "no one to publish as");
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
