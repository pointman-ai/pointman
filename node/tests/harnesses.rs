//! Harnesses as extensions (James, thread 10399 [10869]): core's `extension.install` of codex has the node install its
//! own copy, OpenAI's release binary (James, thread 13661 [14112]: nothing needed on the machine first), and core
//! hears it in an update; `extension.remove` takes it away. A stand-in release (`$POINTMAN_HARNESS_SOURCES`) and a
//! scratch home only: nothing is downloaded, and nothing outside the scratch folder is touched.
mod mock;

use mock::{Ctl, Mock, Node, Opts, Scratch, TOKEN};
use serde_json::{json, Value};

/// This machine as release binaries on GitHub name it (harnesses.rs, release_triple).
fn triple() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", _) => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        _ => "x86_64-unknown-linux-musl",
    }
}

/// Codex CLI's latest release as GitHub's API answers, in `sources/`: 0.150.0, its build for this machine as a
/// .tar.gz, and GitHub's sha-256 of that.
fn codex_release(dir: &Scratch) {
    use sha2::Digest;
    let program = b"#!/bin/sh\necho stand-in\n";
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut h = tar::Header::new_gnu();
    h.set_size(program.len() as u64);
    h.set_mode(0o755);
    tar.append_data(&mut h, format!("codex-{}", triple()), &program[..]).unwrap();
    let tgz = tar.into_inner().unwrap().finish().unwrap();
    let file = dir.path("sources/codex.tar.gz");
    std::fs::write(&file, &tgz).unwrap();
    let mut answer = json!({"tag_name": "rust-v0.150.0", "assets": [{
        "name": format!("codex-{}.tar.gz", triple()),
        "browser_download_url": format!("file://{}", file.display()),
        "digest": format!("sha256:{:x}", sha2::Sha256::digest(&tgz))}]});
    for kind in ["codex-code-mode-host", "bwrap"] {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut h = tar::Header::new_gnu();
        h.set_size(program.len() as u64);
        h.set_mode(0o755);
        let helper = format!("{kind}-{}", triple());
        tar.append_data(&mut h, &helper, &program[..]).unwrap();
        let tgz = tar.into_inner().unwrap().finish().unwrap();
        let file = dir.path(&format!("sources/{kind}.tar.gz"));
        std::fs::write(&file, &tgz).unwrap();
        answer["assets"].as_array_mut().unwrap().push(json!({
            "name": format!("{helper}.tar.gz"),
            "browser_download_url": format!("file://{}", file.display()),
            "digest": format!("sha256:{:x}", sha2::Sha256::digest(&tgz))}));
    }
    std::fs::write(dir.path("sources/codex.json"), answer.to_string()).unwrap();
}

fn setup(dir: &Scratch) {
    for name in ["tools", "home", "state", "sdk", "sources"] {
        std::fs::create_dir_all(dir.path(name)).unwrap();
    }
    codex_release(dir);
    std::fs::write(dir.path("agent.toml"), format!("extensions_dir = \"{}\"\n", dir.path("ext").display())).unwrap();
    std::fs::write(dir.path("allow.toml"), "").unwrap();
}

fn start(dir: &Scratch, core: &Mock) -> Node {
    let tools = dir.path("tools");
    Node::start_with_env(
        dir,
        &core.url(),
        TOKEN,
        &[
            "--extensions",
            "--machine",
            "studio",
            "--config",
            dir.path("agent.toml").to_str().unwrap(),
            "--allow-file",
            dir.path("allow.toml").to_str().unwrap(),
            "--health-tools",
            tools.to_str().unwrap(),
        ],
        &[
            ("HOME", &dir.path("home")),
            ("POINTMAN_AGENT_STATE", &dir.path("state")),
            ("POINTMAN_EXTENSIONS_SDK", &dir.path("sdk")),
            ("POINTMAN_HARNESS_SOURCES", &dir.path("sources")),
        ],
    )
}

/// A job sent to the node, and how it ended (its report's body), with the `update` frames that came while it ran:
/// the node tells core its harnesses before it reports the job.
async fn job(
    core: &mut Mock,
    node: &Node,
    ctl: &tokio::sync::mpsc::UnboundedSender<Ctl>,
    id: u64,
    kind: &str,
    params: Value,
) -> (Value, Vec<Value>) {
    ctl.send(Ctl::Send(json!({"t": "command", "id": id, "kind": kind, "params": params}))).unwrap();
    let path = format!("/v1/node/requests/{id}");
    let mut updates = vec![];
    let ended = core
        .wait(60.0, |e| match e {
            mock::Event::Frame { frame, .. } if frame["t"] == "update" => {
                updates.push(frame);
                None
            }
            mock::Event::Frame { frame, .. }
                if frame["t"] == "call"
                    && frame["path"] == path.as_str()
                    && matches!(frame["body"]["status"].as_str(), Some("done" | "failed")) =>
            {
                Some(frame["body"].clone())
            }
            _ => None,
        })
        .await;
    (ended.unwrap_or_else(|| panic!("no end for {kind}:\n{}", node.log_text())), updates)
}

fn last_harnesses(updates: &[Value]) -> Value {
    updates.iter().rev().map(|u| u["harnesses"].clone()).next().unwrap_or(Value::Null)
}

#[tokio::test]
async fn pm_add_codex_installs_the_nodes_own_copy_and_core_hears_it() {
    let dir = Scratch::new("harnesses");
    setup(&dir);
    let mut core = Mock::start(Opts::default()).await;
    let node = start(&dir, &core);
    let (_, hello, _, ctl) = core.hello(10.0).await.unwrap_or_else(|| panic!("no hello:\n{}", node.log_text()));
    // none here yet, and it says so (an older node leaves `harnesses` out)
    assert_eq!(hello["harnesses"], json!([]), "{hello}");
    // the apps' installs are taken once its extensions are up
    let takes = |f: &Value| f["kinds"].as_array().is_some_and(|k| k.iter().any(|k| k == "extension.install"));
    core.wait(10.0, |e| match e {
        mock::Event::Frame { frame, .. } if frame["t"] == "update" && takes(&frame) => Some(()),
        _ => None,
    })
    .await
    .unwrap_or_else(|| panic!("never took extension.install:\n{}", node.log_text()));

    // core's install: the node's own copy, OpenAI's release binary, in the node's folder
    let (done, updates) = job(&mut core, &node, &ctl, 801, "extension.install", json!({"id": "codex"})).await;
    assert_eq!(
        (done["status"].as_str(), done["message"].as_str()),
        (
            Some("done"),
            Some(
                "Codex CLI 0.150.0 installed on studio, OpenAI's release build, in \
                 ~/.local/share/message-board/harnesses/codex"
            )
        )
    );
    let prefix = dir.path("home/.local/share/message-board/harnesses/codex");
    assert_eq!(std::fs::read_to_string(prefix.join("bin/codex")).unwrap(), "#!/bin/sh\necho stand-in\n");
    // core heard before the job's end
    assert_eq!(
        last_harnesses(&updates),
        json!([{"id": "codex", "version": "0.150.0", "how": "pointman"}]),
        "{updates:?}"
    );

    // a version isn't something a harness keeps to
    let (refused, _) =
        job(&mut core, &node, &ctl, 802, "extension.install", json!({"id": "codex", "want": ">=1"})).await;
    assert_eq!(refused["status"], "failed");
    assert_eq!(refused["message"], "a harness is installed at its newest: `pm add codex`, with no version");

    // removed: its folder goes, and core hears it's gone
    let (gone, updates) = job(&mut core, &node, &ctl, 803, "extension.remove", json!({"id": "codex"})).await;
    assert_eq!(
        (gone["status"].as_str(), gone["message"].as_str()),
        (Some("done"), Some("Codex CLI is gone from studio"))
    );
    assert!(!prefix.exists());
    assert_eq!(last_harnesses(&updates), json!([]), "{updates:?}");

}
