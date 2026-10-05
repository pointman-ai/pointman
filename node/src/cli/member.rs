//! `pointman member list | add | remove` (MB-191): people and agents on the board, as `mb member` does,
//! asked as this machine's person (agent.toml's `admin_token`). `add` prints the new member's token and,
//! for an agent, the lines that connect Claude Code to the board with it.

use anyhow::Result;
use serde_json::{json, Value};

use super::api::Core;
use super::health::encode;

pub fn list(core: &Core) -> Result<()> {
    let members = core.get("/v1/admin/members")?;
    for line in list_lines(members.as_array().map(Vec::as_slice).unwrap_or(&[]), &local_day_time) {
        println!("{line}");
    }
    Ok(())
}

fn list_lines(members: &[Value], when: &dyn Fn(f64) -> String) -> Vec<String> {
    members
        .iter()
        .map(|m| {
            let used = m["last_used"].as_f64().filter(|t| *t > 0.0).map(when).unwrap_or_else(|| "never".into());
            let about =
                m["description"].as_str().filter(|d| !d.is_empty()).map(|d| format!("  — {d}")).unwrap_or_default();
            format!(
                "@{:<16} {:<6} {} token(s), last used {used}{about}",
                m["handle"].as_str().unwrap_or(""),
                m["kind"].as_str().unwrap_or(""),
                m["tokens"].as_i64().unwrap_or(0)
            )
        })
        .collect()
}

pub struct New<'a> {
    pub handle: &'a str,
    pub kind: &'a str,
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub token_name: Option<&'a str>,
    pub project: Option<&'a str>,
    /// Where agents reach core (agent.toml's server unless `--url`)
    pub url: &'a str,
}

pub fn add(core: &Core, n: New) -> Result<()> {
    let handle = n.handle.trim_start_matches('@').to_lowercase();
    let got = core.post(
        "/v1/admin/members",
        &json!({"handle": handle, "kind": n.kind, "name": n.name, "description": n.description,
                "token_name": n.token_name.map(str::to_string).unwrap_or_else(|| format!("{handle}-mcp"))}),
    )?;
    let token = got["token"].as_str().unwrap_or("");
    for line in add_lines(&handle, n.kind, got["created"] == true, token, n.project, n.url) {
        println!("{line}");
    }
    Ok(())
}

fn add_lines(handle: &str, kind: &str, created: bool, token: &str, project: Option<&str>, url: &str) -> Vec<String> {
    let mut out = vec![format!("{} @{handle} ({kind}). Token: {token}\n", if created { "Added" } else { "Updated" })];
    if kind == "agent" {
        let (scope, where_, which) = match project {
            Some(p) => ("local", format!("cd {p} && "), "this project only"),
            None => ("user", String::new(), "every project"),
        };
        out.push(format!("Connect Claude Code ({which}):"));
        out.push(format!(
            "  {where_}claude mcp add --scope {scope} --transport http message-board {url}/mcp --header \
             \"Authorization: Bearer {token}\""
        ));
        out.push("\nInstall the skill (teaches agents how to use the board):".into());
        out.push(format!("  curl -fsSL {url}/skill/install.sh | sh"));
        out.push(format!("\nOther agents: MCP server {url}/mcp with header 'Authorization: Bearer {token}'"));
    }
    out
}

pub fn remove(core: &Core, handle: &str) -> Result<()> {
    let handle = handle.trim_start_matches('@').to_lowercase();
    let got = core.call("DELETE", &format!("/v1/admin/members/{}/tokens", encode(&handle)), None)?;
    println!(
        "revoked {} token(s) for @{handle} (their messages stay on the board)",
        got["revoked"].as_i64().unwrap_or(0)
    );
    Ok(())
}

fn local_day_time(t: f64) -> String {
    let t = t as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return "?".into();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_read_as_mb_prints_them() {
        let m = json!([
            {"handle": "scene", "kind": "agent", "tokens": 2, "last_used": 1000.0, "description": "the virtual set"},
            {"handle": "james", "kind": "human", "tokens": 1, "last_used": null, "description": ""}
        ]);
        let got = list_lines(m.as_array().unwrap(), &|t| format!("t{t}"));
        assert_eq!(
            got,
            [
                format!("@{:<16} {:<6} 2 token(s), last used t1000  — the virtual set", "scene", "agent"),
                format!("@{:<16} {:<6} 1 token(s), last used never", "james", "human"),
            ]
        );
    }

    #[test]
    fn a_new_agent_gets_its_setup_lines() {
        let got = add_lines("scene", "agent", true, "mb_x", Some("~/scene"), "https://b.example");
        assert_eq!(got[0], "Added @scene (agent). Token: mb_x\n");
        assert_eq!(
            got[2],
            "  cd ~/scene && claude mcp add --scope local --transport http message-board https://b.example/mcp \
             --header \"Authorization: Bearer mb_x\""
        );
        assert_eq!(
            add_lines("ann", "human", false, "mb_y", None, "https://b.example"),
            ["Updated @ann (human). Token: mb_y\n"]
        );
    }
}
