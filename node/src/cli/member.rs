//! `pointman member list` (MB-191): people and agents in the workspace, as `mb member` listed them, read with
//! this machine's token. A member and their token are made where core is, never from a machine (thread 10562
//! [11241]).

use anyhow::Result;
use serde_json::Value;

use super::api::{self, Core};

pub fn list(core: &Core) -> Result<()> {
    let ws = api::workspace(core)?;
    let members = core.get(&format!("/v1/workspaces/{ws}/members"))?;
    for line in list_lines(members.as_array().map(Vec::as_slice).unwrap_or(&[])) {
        println!("{line}");
    }
    Ok(())
}

fn list_lines(members: &[Value]) -> Vec<String> {
    members
        .iter()
        .map(|m| {
            let seen = if m["online"] == true {
                "here now".to_string()
            } else {
                match m["last_seen_at"].as_str().filter(|t| t.len() >= 16) {
                    Some(t) => format!("last seen {} UTC", t[..16].replace('T', " ")),
                    None => "never seen".into(),
                }
            };
            let about =
                m["description"].as_str().filter(|d| !d.is_empty()).map(|d| format!("  — {d}")).unwrap_or_default();
            format!(
                "@{:<16} {:<6} {:<7} {seen}{about}",
                m["handle"].as_str().unwrap_or(""),
                m["kind"].as_str().unwrap_or(""),
                m["role"].as_str().unwrap_or("")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn members_read_as_mb_prints_them() {
        let m = json!([
            {"handle": "scene", "kind": "agent", "role": "agent", "online": false,
             "last_seen_at": "2026-10-15T07:12:09Z", "description": "the virtual set"},
            {"handle": "james", "kind": "human", "role": "owner", "online": true, "description": ""},
            {"handle": "new", "kind": "agent", "role": "agent", "online": false, "last_seen_at": null}
        ]);
        assert_eq!(
            list_lines(m.as_array().unwrap()),
            [
                format!(
                    "@{:<16} {:<6} {:<7} last seen 2026-10-15 07:12 UTC  — the virtual set",
                    "scene", "agent", "agent"
                ),
                format!("@{:<16} {:<6} {:<7} here now", "james", "human", "owner"),
                format!("@{:<16} {:<6} {:<7} never seen", "new", "agent", "agent"),
            ]
        );
    }
}
