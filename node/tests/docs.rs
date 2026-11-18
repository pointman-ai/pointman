//! Core's `docs.publish` on the Rust node, end to end against the mock core: the docs built from a
//! checkout and deployed with the Spacesheep CLI (a stand-in, tests/fixtures/spacesheep.py), each page
//! into its own space, and only those that changed.

// Unix only for now: these drive the node through its Unix socket, signals and sh stand-ins (MB-359).
#![cfg(unix)]

mod mock;

use std::path::Path;

use mock::{Ctl, Event, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

fn python() -> &'static str {
    ["/nix/store/xahxrjs30p3mw0a42bqg9ikgkikskw8m-python3-3.14.8/bin/python3", "/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .expect("a python3 for the stand-ins")
}

fn git(repo: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// The repo's build.py, stood in for: every page in docs/dev, each linking to the others where they
/// are (or will be) published, and pages.json listing them.
const BUILD: &str = r#"
import argparse, json, pathlib
ap = argparse.ArgumentParser()
ap.add_argument("--urls"); ap.add_argument("--out"); ap.add_argument("--prefix", default="")
a = ap.parse_args()
urls = json.loads(pathlib.Path(a.urls).read_text())
out = pathlib.Path(a.out)
pages = []
names = sorted(p.stem for p in pathlib.Path("docs/dev").glob("*.md"))
for name in names:
    links = " ".join('<a href="%s">%s</a>' % ((urls.get(n) or {}).get("url") or a.prefix + n, n) for n in names if n != name)
    (out / name).mkdir(parents=True, exist_ok=True)
    text = pathlib.Path("docs/dev/%s.md" % name).read_text()
    (out / name / "index.html").write_text("<title>%s</title>%s<nav>%s</nav>" % (name, text, links))
    pages.append({"name": name, "title": "Docs · " + name, "source": "docs/dev/%s.md" % name,
                  "emoji": "📋" if name == "index" else "", "description": "The " + name + " page"})
(out / "pages.json").write_text(json.dumps(pages))
"#;

/// Each call the stand-in CLI got: its arguments.
fn calls(bin: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(bin.join("calls.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .map(|c| c["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect())
        .collect()
}

/// The value after `flag` in a call.
fn arg<'a>(call: &'a [String], flag: &str) -> Option<&'a str> {
    call.iter().position(|a| a == flag).and_then(|i| call.get(i + 1)).map(String::as_str)
}

/// A job from core, and the node's final report of it.
async fn job(
    core: &mut Mock,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    node: &Node,
    id: i64,
    params: Value,
) -> Value {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": "docs.publish", "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let report = core
        .call(60.0, |f| f["path"] == path && matches!(f["body"]["status"].as_str(), Some("done" | "failed")))
        .await
        .unwrap_or_else(|| panic!("no report of docs.publish:\n{}", node.log_text()));
    report["body"].clone()
}

#[tokio::test]
async fn the_docs_are_published_with_the_spacesheep_cli() {
    let dir = Scratch::new("docs");
    // the repo, and the node's checkout of it (docs_repo)
    let origin = dir.path("origin");
    std::fs::create_dir_all(origin.join("docs/dev/tools")).unwrap();
    std::fs::write(origin.join("docs/dev/index.md"), "# Docs\n").unwrap();
    std::fs::write(origin.join("docs/dev/cli.md"), "# CLI\n").unwrap();
    std::fs::write(origin.join("docs/dev/tools/build.py"), BUILD).unwrap();
    std::fs::write(
        origin.join("docs/dev/tools/spaces.json"),
        r#"{"index": {"url": "https://spacesheep.dev/@james/message-board-docs", "space": "u-index"}}"#,
    )
    .unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "docs"]);
    let checkout = dir.path("checkout");
    git(&dir.0, &["clone", "-q", origin.to_str().unwrap(), checkout.to_str().unwrap()]);
    // uv, stood in for and given to the node ($POINTMAN_UV: it never runs PATH's): `uv run -q --with markdown
    // python <build.py> …` runs it with python3; and the CLI, whose index space is already on Spacesheep
    let bin = dir.path("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("uv"), format!("#!/bin/sh\nshift 5\nexec {} \"$@\"\n", python())).unwrap();
    std::fs::write(bin.join("spacesheep"), include_str!("fixtures/spacesheep.py")).unwrap();
    for f in ["uv", "spacesheep"] {
        std::fs::set_permissions(bin.join(f), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    std::fs::write(bin.join("spaces.json"), r#"{"u-index": "https://spacesheep.dev/@james/message-board-docs"}"#)
        .unwrap();

    std::fs::write(
        dir.path("agent.toml"),
        format!(
            "extensions = []\nextensions_dir = \"{}\"\ndocs_repo = \"{}\"\n",
            dir.path("ext").display(),
            checkout.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
    for d in ["ext", "state", "sdk"] {
        std::fs::create_dir_all(dir.path(d)).unwrap();
    }
    let mut core = Mock::start(Opts::default()).await;
    let (config, allow, key, state, sdk) =
        (dir.path("agent.toml"), dir.path("allow.toml"), dir.path("secret.key"), dir.path("state"), dir.path("sdk"));
    let path = std::path::PathBuf::from(format!("{}:/usr/bin:/bin:/opt/homebrew/bin", bin.display()));
    let uv = bin.join("uv");
    let args = [
        "--extensions",
        "--config",
        config.to_str().unwrap(),
        "--allow-file",
        allow.to_str().unwrap(),
        "--machine",
        "studio",
        "--key-file",
        key.to_str().unwrap(),
    ];
    let vars: Vec<(&str, &Path)> = vec![
        ("POINTMAN_AGENT_STATE", &state),
        ("POINTMAN_EXTENSIONS_PYTHON", Path::new(python())),
        ("POINTMAN_EXTENSIONS_SDK", &sdk),
        ("POINTMAN_UV", &uv),
        ("PATH", &path),
    ];
    let node = Node::start_with_env(&dir, &core.url(), TOKEN, &args, &vars);
    let (_, hello, _, ctl) = core.hello(10.0).await.expect("hello");
    // no extension runs for it: the checkout, uv and the CLI are enough
    let offers = |v: &Value| v["kinds"].as_array().is_some_and(|k| k.contains(&json!("docs.publish")));
    if !offers(&hello) {
        let update = core
            .wait(30.0, |e| match e {
                Event::Frame { frame, .. } if frame["t"] == "update" && offers(&frame) => Some(frame),
                _ => None,
            })
            .await;
        assert!(update.is_some(), "docs.publish never offered:\n{}", node.log_text());
    }

    let done = job(&mut core, &ctl, &node, 701, json!({"person": "james", "commit": "main", "pages": {}})).await;
    assert_eq!(done["status"], "done", "{done}");
    let head = String::from_utf8(
        std::process::Command::new("git").arg("-C").arg(&origin).args(["rev-parse", "HEAD"]).output().unwrap().stdout,
    )
    .unwrap();
    let head = head.trim();
    assert_eq!(done["message"], format!("Published 2 of 2 doc pages at {}: cli, index", &head[..7]));
    let result = &done["result"];
    assert_eq!((result["commit"].as_str(), &result["changed"]), (Some(head), &json!(["cli", "index"])));
    let pages = result["pages"].as_array().unwrap();
    let cli = pages.iter().find(|p| p["name"] == "cli").unwrap();
    let index = pages.iter().find(|p| p["name"] == "index").unwrap();
    // the index into its own space (spaces.json); the new page into a new space beside it
    assert_eq!(
        (index["url"].as_str(), index["space"].as_str()),
        (Some("https://spacesheep.dev/@james/message-board-docs"), Some("u-index"))
    );
    assert_eq!(
        (cli["url"].as_str(), cli["space"].as_str()),
        (Some("https://spacesheep.dev/@james/message-board-cli"), Some("u-message-board-cli"))
    );
    assert_eq!((cli["title"].as_str(), cli["source"].as_str()), (Some("Docs · cli"), Some("docs/dev/cli.md")));
    assert_eq!(cli["sha"].as_str().unwrap().len(), 64);
    let made = calls(&bin);
    assert_eq!(made.len(), 2, "{made:?}");
    let (new, update) = (&made[0], &made[1]);
    assert!(new[0] == "deploy" && new[1].ends_with("/cli/index.html") && new.contains(&"--new".into()), "{new:?}");
    assert_eq!((arg(new, "--slug"), arg(new, "--emoji")), (Some("message-board-cli"), Some("📄")));
    assert_eq!((arg(new, "--title"), arg(new, "--description")), (Some("Docs · cli"), Some("The cli page")));
    assert_eq!(arg(new, "-m"), Some(&head[..7]));
    assert!(new.ends_with(&["--no-manifest".into(), "--json".into()]), "{new:?}");
    assert_eq!((arg(update, "--space"), arg(update, "--slug")), (Some("u-index"), None));
    assert!(!update.contains(&"--new".into()));

    // the same commit again, with core's record: nothing goes up
    let known: serde_json::Map<String, Value> =
        pages.iter().map(|p| (p["name"].as_str().unwrap().to_string(), p.clone())).collect();
    let done = job(&mut core, &ctl, &node, 702, json!({"person": "james", "pages": known})).await;
    assert_eq!(done["message"], format!("The docs at {} haven't changed", &head[..7]));
    assert_eq!(calls(&bin).len(), 2);

    // one page changes on main: only it goes up, into the space it has now
    std::fs::write(origin.join("docs/dev/cli.md"), "# CLI\n\nOne more line.\n").unwrap();
    git(&origin, &["commit", "-qam", "cli"]);
    let done = job(&mut core, &ctl, &node, 703, json!({"person": "james", "commit": "main", "pages": known})).await;
    assert_eq!(done["result"]["changed"], json!(["cli"]), "{done}");
    let made = calls(&bin);
    assert_eq!(made.len(), 3);
    assert_eq!(arg(&made[2], "--space"), Some("u-message-board-cli"));
    // the node's own checkout, where people work, is untouched
    assert!(!std::fs::read_to_string(checkout.join("docs/dev/cli.md")).unwrap().contains("One more line"));

    // a machine that isn't signed in to Spacesheep says so
    std::fs::write(bin.join("signed_out"), "").unwrap();
    let done = job(&mut core, &ctl, &node, 704, json!({"person": "james", "pages": {}})).await;
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (
            Some("failed"),
            Some("publishing the docs: this machine isn't signed in to Spacesheep: run `npx -y spacesheep@latest login` on it")
        )
    );
    // no build folder is left behind
    let left: Vec<_> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("mb-docs-{}-", node.child.id())))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
