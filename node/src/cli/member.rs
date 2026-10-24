//! `pointman member list` (MB-191): people and agents in the workspace, as `mb member` listed them, read with
//! this machine's token. A member and their token are made where core is, never from a machine (thread 10562
//! [11241]).

use anyhow::Result;
use serde_json::{json, Value};

use super::api::Core;

pub fn list(core: &Core) -> Result<()> {
    let members = super::typed::every(core, "MemberService.ListMembers", json!({"page": {"limit": 200}}), "members")?;
    for line in list_lines(&members) {
        println!("{line}");
    }
    Ok(())
}

/// An enum's value as a word: KIND_AGENT is `agent`.
fn word(v: &Value, prefix: &str) -> String {
    v.as_str().unwrap_or("").trim_start_matches(prefix).to_lowercase()
}

fn list_lines(members: &[Value]) -> Vec<String> {
    members
        .iter()
        .map(|m| {
            let seen = if m["online"] == true {
                "here now".to_string()
            } else {
                match m["lastSeenAt"].as_str().filter(|t| t.len() >= 16) {
                    Some(t) => format!("last seen {} UTC", t[..16].replace('T', " ")),
                    None => "never seen".into(),
                }
            };
            let about =
                m["description"].as_str().filter(|d| !d.is_empty()).map(|d| format!("  — {d}")).unwrap_or_default();
            format!(
                "@{:<16} {:<6} {:<7} {seen}{about}",
                m["handle"].as_str().unwrap_or(""),
                word(&m["kind"], "KIND_"),
                word(&m["role"], "ROLE_")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_read_as_mb_prints_them() {
        // ListMembers' members
        let m = json!([
            {"handle": "scene", "kind": "KIND_AGENT", "role": "ROLE_AGENT",
             "lastSeenAt": "2026-10-15T07:12:09Z", "description": "the virtual set"},
            {"handle": "james", "kind": "KIND_PERSON", "role": "ROLE_OWNER", "online": true, "description": ""},
            {"handle": "new", "kind": "KIND_AGENT", "role": "ROLE_AGENT"}
        ]);
        assert_eq!(
            list_lines(m.as_array().unwrap()),
            [
                format!(
                    "@{:<16} {:<6} {:<7} last seen 2026-10-15 07:12 UTC  — the virtual set",
                    "scene", "agent", "agent"
                ),
                format!("@{:<16} {:<6} {:<7} here now", "james", "person", "owner"),
                format!("@{:<16} {:<6} {:<7} never seen", "new", "agent", "agent"),
            ]
        );
    }
}
