//! The calls' engine (docs/dev/calls.md, "The node"; VOICE-16): voicelab's Python package (node/engine), built into
//! this binary (build.rs) and written out for the node to run, so it's installed and updated with the node and never
//! through the extensions registry. It runs on an extension's host (host.rs), as `calls`, from its own environment
//! (synced from its uv.lock by the node's uv, as a Python extension's is), and speaks the seam in node/engine's
//! README: `engine.*` requests from the node, and the extension methods' `pane.*` and `agents.*` with their meanings.
//! The node offers it to nobody: it's no extension core knows, and no pane.open names it.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::manifest::Manifest;

include!(concat!(env!("OUT_DIR"), "/call_engine.rs"));

/// The engine's host's id: in logs, and as the owner of the live sessions it joins.
pub const ID: &str = "calls";

/// Its manifest, the node's own: Python 3.12 from its uv.lock, agents' live sessions, and the one pane, a call's.
const MANIFEST: &str = r#"
[extension]
id = "calls"
name = "Calls"
version = "0.1.0"

[run]
command = ["python", "-m", "pointman_voice_engine"]
runtime = "python3.12"

[permissions]
agents = true

[[panes]]
id = "call"
title = "Call"
format = "call"
"#;

/// Its module that says whether its voice models are on this machine (exit 0), without the network.
pub const MODELS: &str = "pointman_voice_engine.models";

/// Its packages, roughly, in GB to download and on disk (uv.lock's wheels, 25 Dec 2026): PyTorch, and on Linux CUDA's
/// libraries.
const PACKAGES_GB: (f64, f64) = if cfg!(target_os = "linux") { (4.7, 8.6) } else { (0.4, 1.5) };
/// Its voice models (models.py's), the same downloaded as on disk.
const MODELS_GB: f64 = if cfg!(target_os = "linux") { 2.0 } else { 2.9 };
/// Room left free beside them.
const SPARE_GB: f64 = 2.0;

/// What's fetched before it runs, to log; Err when `free` GB hasn't room for it.
pub fn room(packages: bool, models: bool, free: Option<f64>) -> Result<String, String> {
    let (mut download, mut disk, mut what) = (0.0, 0.0, vec![]);
    if packages {
        (download, disk) = PACKAGES_GB;
        what.push("packages");
    }
    if models {
        (download, disk) = (download + MODELS_GB, disk + MODELS_GB);
        what.push("voice models");
    }
    let (what, need) = (what.join(" and "), disk + SPARE_GB);
    match free {
        Some(free) if free < need => Err(format!(
            "its {what} need {need:.1} GB free on this machine, which has {free:.1} GB: free some space, then call again"
        )),
        _ => Ok(format!("fetching its {what} first, about {download:.1} GB to download and {disk:.1} GB on disk")),
    }
}

/// Whether this build has the engine in it.
pub fn built_in() -> bool {
    ENGINE.iter().any(|(f, _)| *f == "pointman_voice_engine/__main__.py")
}

/// The engine's folder name: the start of its files' SHA-256, so another build's engine is another folder (and its
/// environment is synced again only when its uv.lock changed: pyenv.rs stamps it).
pub fn name() -> String {
    let mut h = Sha256::new();
    for (file, text) in ENGINE {
        h.update(file.as_bytes());
        h.update([0]);
        h.update(text.as_bytes());
        h.update([0]);
    }
    format!("{:x}", h.finalize())[..16].to_string()
}

/// The built-in engine in `<state_dir>/engine/<name>`, whole, as extensions/sdk.rs writes the SDK: into a folder of
/// its own, renamed into place, and written again if a file there isn't the built-in one; other builds' go. Its path.
pub fn write(state_dir: &Path) -> std::io::Result<PathBuf> {
    let root = state_dir.join("engine");
    let name = name();
    let dest = root.join(&name);
    let whole = ENGINE.iter().all(|(file, text)| std::fs::read_to_string(dest.join(file)).is_ok_and(|t| t == *text));
    if !whole {
        std::fs::create_dir_all(&root)?;
        let tmp = root.join(format!(".{name}.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for (file, text) in ENGINE {
            let path = tmp.join(file);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, text)?;
        }
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&tmp, &dest)?;
    }
    for e in std::fs::read_dir(&root)?.flatten() {
        if e.file_name().to_str() != Some(name.as_str()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(dest)
}

/// The engine's manifest, as its host reads one.
pub fn manifest() -> Manifest {
    toml::from_str(MANIFEST).expect("the engine's manifest is the node's own")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_is_built_in_and_written_whole() {
        assert!(built_in(), "node/engine's package is built in");
        let files: Vec<&str> = ENGINE.iter().map(|(f, _)| *f).collect();
        for want in ["pyproject.toml", "uv.lock", "pointman_voice_engine/server.py"] {
            assert!(files.contains(&want), "{files:?}");
        }
        assert!(!files.iter().any(|f| f.starts_with("tests/")), "its tests stay in the repo");
        let state = std::env::temp_dir().join(format!("mbn-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(state.join("engine/0123456789abcdef")).unwrap();
        let dir = write(&state).unwrap();
        assert_eq!(dir, state.join("engine").join(name()));
        for (file, text) in ENGINE {
            assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), *text);
        }
        assert!(!state.join("engine/0123456789abcdef").exists(), "another build's goes");
        let m = manifest();
        assert_eq!((m.id(), m.pane("call").map(|p| p.format.as_str())), (ID, Some("call")));
        assert!(m.permissions.agents);
        std::fs::remove_dir_all(&state).unwrap();
    }
}
