//! The Python a `runtime = "python3.x"` extension runs on, from uv (docs/dev/extensions.md; MB-379 step 2,
//! patchbay in thread 5827 [6687]). One that ships a lockfile (`uv.lock` beside its `pyproject.toml`) gets
//! an environment of its own, synced from that lockfile, so extensions never share packages; one without
//! gets uv's Python of the version its manifest names. Never the uv tool's environment, which nothing
//! updates since MB-379.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::{Digest, Sha256};

/// The file in an extension's environment that says which lockfile it was synced from.
const SYNCED: &str = ".pointman-synced";

/// The version `runtime` names: "python3.12" is "3.12".
fn version(runtime: &str) -> Result<&str, String> {
    runtime
        .strip_prefix("python")
        .filter(|v| v.starts_with('3') && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .ok_or_else(|| format!("runtime {runtime:?} isn't python3.x"))
}

/// Whether `env_dir` is an environment made here before, from this lockfile or an older one (whose sync downloads only
/// what changed).
pub fn made(env_dir: &Path) -> bool {
    env_dir.join("bin/python").is_file() && env_dir.join(SYNCED).is_file()
}

/// The Python an extension in `root` runs on: with a lockfile, `env_dir`, synced from it when it isn't
/// already (the stamp in it says which lockfile it was made from), else uv's for its version. uv runs in
/// `scratch`, a folder of the node's, so it never takes up a project or environment it happens to be in.
/// Whether it synced, too: that's the slow part (packages download).
pub fn python_for(
    uv: &Path,
    runtime: &str,
    root: &Path,
    env_dir: &Path,
    scratch: &Path,
) -> Result<(PathBuf, bool), String> {
    let version = version(runtime)?;
    if !root.join("uv.lock").is_file() {
        return find(uv, version, scratch).map(|p| (p, false));
    }
    let stamp = stamp(root, version)?;
    let python = env_dir.join("bin/python");
    if python.is_file() && std::fs::read_to_string(env_dir.join(SYNCED)).is_ok_and(|s| s.trim() == stamp) {
        return Ok((python, false));
    }
    let out = uv_in(uv, scratch)
        .args(["sync", "--frozen", "--no-install-project", "--no-dev", "--python", version, "--project"])
        .arg(root)
        .env("UV_PROJECT_ENVIRONMENT", env_dir)
        .output()
        .map_err(|e| format!("couldn't run {}: {e}", uv.display()))?;
    if !out.status.success() {
        return Err(format!("uv couldn't make its environment from uv.lock: {}", said(&out)));
    }
    if !python.is_file() {
        return Err(format!("uv made its environment, with no {}", python.display()));
    }
    std::fs::write(env_dir.join(SYNCED), &stamp).map_err(|e| format!("its environment's stamp: {e}"))?;
    Ok((python, true))
}

/// uv's own Python of `version`, installed by uv first if it has none. A workflow's python3 step runs on it too
/// (FLOW-53). Never a virtualenv: without --system, a `.venv` in `scratch` or any folder above it comes first, even
/// with --managed-python (shipwright, thread 24228 [26450]); never another Python on the machine either.
pub fn find(uv: &Path, version: &str, scratch: &Path) -> Result<PathBuf, String> {
    let look = || {
        uv_in(uv, scratch)
            .args(["python", "find", "--no-project", "--system", "--managed-python", version])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
            .filter(|p| p.is_file())
    };
    if let Some(python) = look() {
        return Ok(python);
    }
    let out = uv_in(uv, scratch)
        .args(["python", "install", version])
        .output()
        .map_err(|e| format!("couldn't run {}: {e}", uv.display()))?;
    if !out.status.success() {
        return Err(format!("uv couldn't install Python {version}: {}", said(&out)));
    }
    look().ok_or_else(|| format!("uv installed Python {version} and doesn't find it"))
}

/// uv, run in `scratch` and outside any environment the node itself is in.
fn uv_in(uv: &Path, scratch: &Path) -> Command {
    let mut cmd = Command::new(uv);
    cmd.current_dir(scratch).env_remove("VIRTUAL_ENV").env_remove("UV_PROJECT_ENVIRONMENT");
    cmd
}

/// Which lockfile (and Python) an environment is made from.
fn stamp(root: &Path, version: &str) -> Result<String, String> {
    let mut h = Sha256::new();
    for file in ["uv.lock", "pyproject.toml"] {
        let text = std::fs::read(root.join(file)).map_err(|e| format!("its {file}: {e}"))?;
        h.update(file.as_bytes());
        h.update([0]);
        h.update(&text);
        h.update([0]);
    }
    h.update(version.as_bytes());
    Ok(format!("{:x}", h.finalize())[..16].to_string())
}

/// What a program said when it failed: its last lines.
fn said(out: &Output) -> String {
    let text = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_names_a_python_3_version() {
        assert_eq!(version("python3.12"), Ok("3.12"));
        assert_eq!(version("python3"), Ok("3"));
        assert!(version("binary").is_err() && version("python").is_err() && version("python2.7").is_err());
        assert!(version("python3.12; rm -rf").is_err());
    }

    /// uv where this machine has it: the node's own, else (for these tests only) one on PATH. These need it (and
    /// its Python 3.12, kept by uv), so they say so and pass without.
    fn uv() -> Option<PathBuf> {
        let on_path = || std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("uv")).find(|u| u.is_file());
        let uv = crate::config::find_uv().or_else(on_path);
        if uv.is_none() {
            eprintln!("no uv on this machine: skipped");
        }
        uv
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pointman-pyenv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_extension_without_a_lockfile_runs_on_uvs_python() {
        let Some(uv) = uv() else { return };
        let dir = scratch("plain");
        let (python, synced) = python_for(&uv, "python3.12", &dir, &dir.join("env"), &dir).unwrap();
        assert!(!synced && python.is_file(), "{}", python.display());
        let out = Command::new(&python).args(["-c", "import sys; print(sys.version_info[:2])"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "(3, 12)");
        assert!(!dir.join("env").exists(), "no environment of its own");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_extension_with_a_lockfile_gets_its_own_environment_once_until_the_lockfile_changes() {
        let Some(uv) = uv() else { return };
        let dir = scratch("locked");
        let root = dir.join("ext");
        std::fs::create_dir_all(&root).unwrap();
        // a project with no packages: uv locks and syncs it offline
        std::fs::write(
            root.join("pyproject.toml"),
            "[project]\nname = \"demo\"\nversion = \"0.1.0\"\nrequires-python = \">=3.12\"\ndependencies = []\n",
        )
        .unwrap();
        let locked =
            Command::new(&uv).args(["lock", "--offline", "--project"]).arg(&root).current_dir(&dir).output().unwrap();
        assert!(locked.status.success(), "{}", String::from_utf8_lossy(&locked.stderr));
        let env = dir.join("state/venv");
        let (python, synced) = python_for(&uv, "python3.12", &root, &env, &dir).unwrap();
        assert!(synced && python.starts_with(&env) && python.is_file(), "{}", python.display());
        assert!(!root.join(".venv").exists(), "nothing written into the extension's own folder");
        // the same lockfile: kept, not synced again
        assert_eq!(python_for(&uv, "python3.12", &root, &env, &dir).unwrap(), (python.clone(), false));
        // a changed one: synced again
        let pyproject = std::fs::read_to_string(root.join("pyproject.toml")).unwrap();
        std::fs::write(root.join("pyproject.toml"), pyproject.replace("0.1.0", "0.2.0")).unwrap();
        let relocked =
            Command::new(&uv).args(["lock", "--offline", "--project"]).arg(&root).current_dir(&dir).output().unwrap();
        assert!(relocked.status.success(), "{}", String::from_utf8_lossy(&relocked.stderr));
        assert_eq!(python_for(&uv, "python3.12", &root, &env, &dir).unwrap(), (python, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lockfile_uv_cant_sync_says_why() {
        let Some(uv) = uv() else { return };
        let dir = scratch("broken");
        std::fs::write(dir.join("pyproject.toml"), "[project]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
        std::fs::write(dir.join("uv.lock"), "this isn't a lockfile\n").unwrap();
        let err = python_for(&uv, "python3.12", &dir, &dir.join("env"), &dir).unwrap_err();
        assert!(err.starts_with("uv couldn't make its environment from uv.lock: "), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
