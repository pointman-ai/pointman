//! OpenCode v2 keeps machine credentials in its data DB, separately from agent configuration.
//! Its custom config merges with other sources, so private HOME/config alone is not sufficient.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

/// Ambient OpenCode redirects must not select a global config, another database or a shared server.
pub const NOT_INHERITED: &[&str] = &[
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_DIR",
    "OPENCODE_CONFIG_CONTENT",
    "OPENCODE_TEST_HOME",
    "OPENCODE_DB",
    "OPENCODE_SERVER",
    "OPENCODE_SERVER_URL",
    "OPENCODE_PASSWORD",
    "OPENCODE_MODELS_PATH",
];

/// Resolve before HOME changes. XDG relative paths are invalid and use the machine home fallback.
pub fn data_home(machine_home: &Path, xdg: Option<&std::ffi::OsStr>) -> PathBuf {
    xdg.map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| machine_home.join(".local/share"))
}

pub fn environment(home: &Path, data: &Path) -> BTreeMap<String, String> {
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    BTreeMap::from([
        ("HOME".into(), path(home.to_path_buf())),
        ("XDG_DATA_HOME".into(), path(data.to_path_buf())),
        ("XDG_CONFIG_HOME".into(), path(home.join(".config"))),
        ("XDG_STATE_HOME".into(), path(home.join(".local/state"))),
        ("XDG_CACHE_HOME".into(), path(home.join(".cache"))),
        ("OPENCODE_CONFIG_DIR".into(), path(home.join(".config/opencode"))),
        ("OPENCODE_CONFIG".into(), path(home.join(".config/opencode/opencode.json"))),
        ("OPENCODE_CONFIG_CONTENT".into(), "{}".into()),
        ("OPENCODE_TEST_HOME".into(), path(home.to_path_buf())),
        ("OPENCODE_CONFIG_PROJECT_DISABLE".into(), "1".into()),
        ("OPENCODE_DISABLE_PROJECT_CONFIG".into(), "1".into()),
        ("OPENCODE_DISABLE_CLAUDE_CODE".into(), "1".into()),
        ("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS".into(), "1".into()),
        ("OPENCODE_DISABLE_CHANNEL_DB".into(), "1".into()),
    ])
}

/// Only node-granted servers are translated; a config's old MCP map is replaced by the caller.
pub fn servers(servers: &Value) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (name, server) in servers.as_object().into_iter().flatten() {
        let value = if let Some(url) = server["url"].as_str() {
            json!({"type":"remote", "url":url, "headers":server.get("headers").cloned().unwrap_or(json!({})),
                   "oauth":false, "enabled":true})
        } else if let Some(command) = server["command"].as_str().filter(|s| !s.is_empty()) {
            let mut argv = vec![Value::String(command.into())];
            if let Some(args) = server.get("args") {
                let args = args
                    .as_array()
                    .filter(|a| a.iter().all(Value::is_string))
                    .ok_or("OpenCode MCP command arguments must be strings")?;
                argv.extend(args.clone());
            }
            json!({"type":"local", "command":argv,
                   "environment":server.get("env").cloned().unwrap_or(json!({})), "enabled":true})
        } else {
            return Err("OpenCode MCP server needs a URL or a command".into());
        };
        out.insert(name.clone(), value);
    }
    Ok(out)
}

/// System/MDM config cannot be overridden safely by a private user config; don't bypass it.
pub fn system_paths(machine_home: &Path) -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from("/etc/opencode/opencode.json"), PathBuf::from("/etc/opencode/opencode.jsonc")];
    if cfg!(target_os = "macos") {
        paths.extend([
            PathBuf::from("/Library/Application Support/opencode/opencode.json"),
            PathBuf::from("/Library/Application Support/opencode/opencode.jsonc"),
            PathBuf::from("/Library/Managed Preferences/ai.opencode.managed.plist"),
        ]);
        if let Some(user) = machine_home.file_name() {
            paths.push(Path::new("/Library/Managed Preferences").join(user).join("ai.opencode.managed.plist"));
        }
    }
    paths
}

pub fn check_system(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        match std::fs::symlink_metadata(path) {
            Ok(_) => {
                return Err("OpenCode managed configuration is present; Pointman cannot isolate its servers".into())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err("OpenCode managed configuration could not be checked".into()),
        }
    }
    Ok(())
}

/// Use the node's own Python bootstrap, never a person's sqlite command or their Python config.
/// The script opens only config metadata read-only and returns a status, never credentials or values.
pub fn check_data(data: &Path) -> Result<(), String> {
    let data = data.join("opencode");
    let exists =
        |name| data.join(name).try_exists().map_err(|_| "OpenCode configuration metadata could not be checked");
    if !exists("opencode.db")? && !exists("auth.json")? {
        return Ok(());
    }
    let uv = crate::config::find_uv().ok_or("OpenCode configuration check needs Pointman's Python runtime")?;
    let mut child = Command::new(uv)
        .args([
            "run",
            "--no-project",
            "--no-config",
            "--python",
            "3.12",
            "python",
            "-I",
            "-c",
            include_str!("opencode_config.py"),
        ])
        .arg(&data)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "OpenCode configuration metadata could not be checked".to_string())?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) if status.code() == Some(2) => {
                return Err("OpenCode has remote managed configuration; Pointman cannot isolate its servers".into())
            }
            Ok(Some(_)) => return Err("OpenCode configuration metadata could not be checked".into()),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("OpenCode configuration metadata could not be checked".into());
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("OpenCode configuration metadata check timed out".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_config_preserves_only_machine_data_and_not_global_home() {
        let original = Path::new("/Users/machine");
        assert_eq!(data_home(original, None), original.join(".local/share"));
        assert_eq!(data_home(original, Some(std::ffi::OsStr::new("relative"))), original.join(".local/share"));
        let data = data_home(original, Some(std::ffi::OsStr::new("/machine/data")));
        let env = environment(Path::new("/agent/home"), &data);
        assert_eq!(env["XDG_DATA_HOME"], "/machine/data");
        assert_eq!(env["HOME"], "/agent/home");
        assert_eq!(env["OPENCODE_CONFIG"], "/agent/home/.config/opencode/opencode.json");
        assert_eq!(env["OPENCODE_CONFIG_CONTENT"], "{}");
        assert!(!env.contains_key("OPENCODE_DB"));
    }
    #[test]
    fn granted_mcp_servers_take_native_shapes_without_unrelated_values() {
        let native =
            servers(&json!({"board":{"type":"http","url":"http://localhost/mcp","headers":{"Authorization":"test"}},
            "local":{"command":"tool","args":["--json"],"env":{"MODE":"test"},"private":"discard"}}))
            .unwrap();
        assert_eq!(
            native["board"],
            json!({"type":"remote","url":"http://localhost/mcp","headers":{"Authorization":"test"},"oauth":false,"enabled":true})
        );
        assert_eq!(
            native["local"],
            json!({"type":"local","command":["tool","--json"],"environment":{"MODE":"test"},"enabled":true})
        );
        assert!(servers(&json!({})).unwrap().is_empty());
        assert!(servers(&json!({"bad":{"command":"tool","args":[1]}})).is_err());
        assert!(servers(&json!({"bad":{}})).is_err());
    }
    #[test]
    fn managed_files_refuse_a_run_without_reading_their_contents() {
        let dir = std::env::temp_dir().join(format!("pointman-opencode-policy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("policy.json");
        assert!(check_system(&[file.clone()]).is_ok());
        std::fs::write(&file, "private contents").unwrap();
        assert!(check_system(&[file]).unwrap_err().contains("managed configuration"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
