//! Mistral Vibe's MCP servers: `[[mcp_servers]]` in `$VIBE_HOME/config.toml`, a list of tables each with its `name`
//! and `transport` (vibe 3.1.0's core/config/models.py: MCPStreamableHttp, MCPStdio). HTTP headers go in a static
//! `auth` table, the form its legacy top-level `headers` are promoted to.

use serde_json::{json, Map, Value};

/// Only node-granted servers, in the node's order; the caller replaces the whole list each wake.
pub fn servers(servers: &Value) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (name, server) in servers.as_object().into_iter().flatten() {
        let mut entry = Map::new();
        entry.insert("name".into(), json!(name));
        if let Some(url) = server["url"].as_str().filter(|s| !s.is_empty()) {
            entry.insert("transport".into(), json!("streamable-http"));
            entry.insert("url".into(), json!(url));
            let headers = server.get("headers").cloned().unwrap_or(json!({}));
            if !headers.as_object().is_some_and(|h| h.values().all(Value::is_string)) {
                return Err("Vibe MCP headers must be text".into());
            }
            entry.insert("auth".into(), json!({"type": "static", "headers": headers}));
        } else if let Some(command) = server["command"].as_str().filter(|s| !s.is_empty()) {
            entry.insert("transport".into(), json!("stdio"));
            entry.insert("command".into(), json!(command));
            let args = server.get("args").cloned().unwrap_or(json!([]));
            if !args.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
                return Err("Vibe MCP command arguments must be strings".into());
            }
            entry.insert("args".into(), args);
            let env = server.get("env").cloned().unwrap_or(json!({}));
            if !env.as_object().is_some_and(|e| e.values().all(Value::is_string)) {
                return Err("Vibe MCP environment values must be text".into());
            }
            entry.insert("env".into(), env);
        } else {
            return Err("Vibe MCP server needs a URL or a command".into());
        }
        out.push(Value::Object(entry));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn granted_servers_become_vibes_named_list_without_unrelated_values() {
        let list = servers(&json!({
            "board": {"type": "http", "url": "http://127.0.0.1:19090/mcp", "headers": {"Authorization": "Bearer t"}},
            "local": {"command": "tool", "args": ["--json"], "env": {"MODE": "test"}, "private": "discard"},
        }))
        .unwrap();
        assert_eq!(
            list,
            vec![
                json!({"name": "board", "transport": "streamable-http", "url": "http://127.0.0.1:19090/mcp",
                       "auth": {"type": "static", "headers": {"Authorization": "Bearer t"}}}),
                json!({"name": "local", "transport": "stdio", "command": "tool", "args": ["--json"],
                       "env": {"MODE": "test"}}),
            ]
        );
        assert!(servers(&json!({})).unwrap().is_empty());
        assert!(servers(&json!({"bad": {"command": "tool", "args": [1]}})).is_err());
        assert!(servers(&json!({"bad": {"url": "http://x", "headers": {"A": 1}}})).is_err());
        assert!(servers(&json!({"bad": {}})).is_err());
    }
}
