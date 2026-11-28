//! OpenCode v2 keeps machine credentials in its data DB, separately from agent configuration.
//! Agent configuration uses a private HOME and XDG config root.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
}
