//! `pointman secrets run TICKET -- cmd …`: a vault secret for one command, without anyone seeing it.
//! The ticket is one use, from the use_secret tool, so core knows which session
//! asked and its access list applies. Variables are set for that command only; a whole file goes in a
//! private temporary folder (its path in `$MB_SECRET_FILE`, or `--file-var`), removed afterwards.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Result};
use pointman_vault::MachineKey;
use serde_json::json;

use super::api::Core;

/// In an agent's run (MB_RUN_ID, MB_RUN_LOGS): what it's given, as salted hashes in the run's masks file, never the
/// values, so its trace hides them before they leave the machine (traces.rs, MB-669).
fn note_for_trace<'a>(values: impl Iterator<Item = &'a str>) {
    let (Some(run), Some(logs)) = (
        crate::config::env("RUN_ID").and_then(|r| r.to_str()?.parse::<i64>().ok()),
        std::env::var_os("MB_RUN_LOGS").map(PathBuf::from),
    ) else {
        return;
    };
    let hashed: Vec<crate::traces::Hashed> = values.filter(|v| v.len() >= 6).map(crate::traces::Hashed::of).collect();
    if let Err(e) = crate::traces::note_given(&logs, run, &hashed) {
        eprintln!("pointman: couldn't note the secret for run {run}'s trace to hide: {e}");
    }
}

/// Runs the command with the secret and returns its exit code.
pub fn run(
    core: &Core,
    machine: &str,
    key_file: &Path,
    ticket: &str,
    file_var: &str,
    command: &[String],
) -> Result<i32> {
    let command = match command.first().map(String::as_str) {
        Some("--") => &command[1..],
        _ => command,
    };
    let Some(program) = command.first() else { bail!("what to run: pointman secrets run TICKET -- <command>") };
    if !key_file.exists() {
        // MachineKey::load would make one, and nothing is sealed to a new key
        bail!("this machine has no key for secrets ({}): its node makes one when it starts", key_file.display());
    }
    let name = Path::new(program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let got =
        core.post("/v1/node/agent/vault/redeem", &json!({"ticket": ticket, "machine": machine, "command": name}))?;
    let key = MachineKey::load(key_file).map_err(|e| anyhow!("{e}"))?;
    let sealed = got["sealed"].as_str().unwrap_or_default();
    let payload =
        pointman_vault::unseal(sealed, &key, got["secret_id"].as_i64().unwrap_or_default()).map_err(|e| anyhow!("{e}"))?;
    let mut cmd = Command::new(program);
    cmd.args(&command[1..]);
    let mut folder = None;
    if let Ok(vars) = pointman_vault::environment(&payload) {
        note_for_trace(vars.iter().map(|(_, v)| v.as_str()));
        cmd.envs(vars);
    } else {
        let (file_name, data) = pointman_vault::file_bytes(&payload).map_err(|e| anyhow!("{e}"))?;
        // a key file's values (a PEM's are hidden by their shape anyway)
        let values = crate::traces::file_values(&String::from_utf8_lossy(&data));
        note_for_trace(values.iter().map(String::as_str));
        let dir = private_dir()?;
        let target = dir.join(file_name);
        folder = Some(dir);
        write_private(&target, &data)?;
        cmd.env(file_var, &target);
    }
    drop(payload);
    let status = cmd.status();
    if let Some(dir) = folder {
        let _ = std::fs::remove_dir_all(dir);
    }
    match status {
        Ok(s) => Ok(s.code().unwrap_or(1)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("no command {program:?}"),
        Err(e) => bail!("running {program:?}: {e}"),
    }
}

/// A new folder only this user can enter, in the temporary folder.
#[cfg(unix)]
fn private_dir() -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir();
    for n in 0..100u32 {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let dir = base.join(format!("mb-secret-{}-{nanos:x}{n}", std::process::id()));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => bail!("making a private folder in {}: {e}", base.display()),
        }
    }
    bail!("couldn't make a private folder in {}", base.display())
}

/// Windows: owner-only folders aren't there yet (MB-361).
#[cfg(windows)]
fn private_dir() -> Result<PathBuf> {
    bail!("{}", crate::compat::not_yet("a private folder for a secret"))
}

#[cfg(unix)]
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(data)?;
    Ok(())
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn write_private(path: &Path, _data: &[u8]) -> Result<()> {
    bail!("{}", crate::compat::not_yet(&format!("writing {} owner-only", path.display())))
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_dir().unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let f = dir.join("key.json");
        write_private(&f, b"{}").unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(write_private(&f, b"again").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_key_no_ticket_spent() {
        // the key's missing: it says so before asking core, so the one-use ticket isn't spent
        let core = Core::new("http://127.0.0.1:9", "t").unwrap();
        let e =
            run(&core, "m", Path::new("/nonexistent/secret.key"), "tk", "MB_SECRET_FILE", &["--".into(), "env".into()])
                .unwrap_err();
        assert!(e.to_string().contains("no key for secrets"), "{e}");
        let e =
            run(&core, "m", Path::new("/nonexistent/secret.key"), "tk", "MB_SECRET_FILE", &["--".into()]).unwrap_err();
        assert!(e.to_string().contains("what to run"), "{e}");
    }
}
