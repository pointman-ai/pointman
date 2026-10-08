//! `pointman nodes` and `pointman integrations` (MB-191): what core knows about the workspace's nodes
//! and integrations, asked as this machine's person (agent.toml's `admin_token`), printed as `mb` prints
//! them.

use anyhow::Result;
use serde_json::Value;

use super::api::{self, Core};

pub fn nodes(core: &Core) -> Result<()> {
    let ws = api::workspace(core)?;
    let got = core.get(&format!("/v1/workspaces/{ws}/nodes"))?;
    let lines = node_lines(got.as_array().map(Vec::as_slice).unwrap_or(&[]), &local_hhmm);
    println!("{}", if lines.is_empty() { "no nodes".to_string() } else { lines.join("\n") });
    Ok(())
}

pub fn integrations(core: &Core) -> Result<()> {
    let ws = api::workspace(core)?;
    let got = core.get(&format!("/v1/workspaces/{ws}/extensions"))?; // MB-237: integrations are extensions
    let lines = integration_lines(got.as_array().map(Vec::as_slice).unwrap_or(&[]));
    println!("{}", if lines.is_empty() { "no integrations".to_string() } else { lines.join("\n") });
    Ok(())
}

/// Each node, how it reaches core, what it takes, and its resident sessions (`mb nodes`). `when` turns
/// an ISO time into the HH:MM shown.
fn node_lines(nodes: &[Value], when: &dyn Fn(Option<&str>) -> String) -> Vec<String> {
    let mut out = vec![];
    for n in nodes {
        let stream = n["via"] == "stream";
        let kinds: Vec<&str> = list(&n["kinds"]).iter().filter_map(Value::as_str).collect();
        let takes = if !kinds.is_empty() {
            kinds.join(", ")
        } else if stream {
            "nothing".into()
        } else {
            "everything else".into()
        };
        let state = if stream {
            "online since ?".to_string() // core doesn't say since when (as mb's RemoteAdmin)
        } else if n["online"] == true {
            "online".to_string()
        } else {
            format!("last seen {}", when(n["last_seen_at"].as_str()))
        };
        out.push(format!(
            "{:<24} {:<6} {:<8} {:<20} on {}",
            s(&n["name"]),
            if stream { "stream" } else { "https" },
            or_q(&n["version"]),
            state,
            or_q(&n["machine"])
        ));
        out.push(format!("{:<24} takes {takes}", ""));
        let exts = list(&n["extensions"]);
        if !exts.is_empty() {
            let runs: Vec<String> = exts
                .iter()
                .map(|e| format!("{} {} ({})", or_none(&e["id"]), or_q(&e["version"]), or_q(&e["state"])))
                .collect();
            out.push(format!("{:<24} runs {}", "", runs.join(", ")));
        }
        for x in list(&n["sessions"]) {
            let thread = s(&x["thread"]);
            out.push(format!(
                "{:<24} @{} #{}: {} since {}",
                "",
                s(&x["handle"]),
                thread.strip_prefix("thr_").unwrap_or(thread),
                s(&x["state"]),
                when(x["state_since"].as_str())
            ));
        }
    }
    out
}

/// Each of the workspace's extensions (MB-237), where it runs (core or node) and its state, the
/// machines running it and the agents a behaviour is on for (`pointman integrations`): ready ones
/// first, then by name.
pub(super) fn integration_lines(items: &[Value]) -> Vec<String> {
    let mut sorted: Vec<&Value> = items.iter().collect();
    sorted.sort_by_key(|i| (i["state"] != "ready", s(&i["name"]).to_lowercase()));
    let mut out = vec![];
    for i in sorted {
        out.push(format!("{:<20} {:<10} {}", s(&i["name"]), or_q(&i["runs_in"]), s(&i["state"])));
        for n in list(&i["nodes"]) {
            let where_ = n["machine"].as_str().or(n["node"].as_str()).unwrap_or("?");
            let mut line = format!("{:<20} on {where_}: {}", "", or_q(&n["state"]));
            if let Some(v) = n["version"].as_str().filter(|v| !v.is_empty()) {
                line += &format!(" ({v})");
            }
            if let Some(v) = n["via"].as_str().filter(|v| !v.is_empty()) {
                line += &format!(", via {v}");
            }
            out.push(line);
        }
        let could: Vec<&str> = list(&i["could_add"]).iter().filter_map(Value::as_str).collect();
        if !could.is_empty() {
            out.push(format!("{:<20} could add on {}", "", could.join(", ")));
        }
        let agents: Vec<String> = list(&i["agents"]).iter().filter_map(Value::as_str).map(|a| format!("@{a}")).collect();
        if !agents.is_empty() {
            out.push(format!("{:<20} on for {}", "", agents.join(", ")));
        }
    }
    out
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// A value, or "?" when it's missing or empty (Python's `x or '?'`).
fn or_q(v: &Value) -> String {
    v.as_str().filter(|x| !x.is_empty()).unwrap_or("?").to_string()
}

/// A value as Python's f-string prints it: None when missing.
fn or_none(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| "None".into())
}

/// `2026-10-05T15:40:12.5Z` (or `+08:00`) as seconds since 1970; None when it isn't one.
pub fn epoch(iso: &str) -> Option<i64> {
    let b = iso.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b' ') {
        return None;
    }
    let num = |a: usize, z: usize| iso.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let mut rest = &iso[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) => {
            let sign = if r.starts_with('-') { -1 } else { 1 };
            sign * (r.get(1..3)?.parse::<i64>().ok()? * 3600 + r.get(4..6)?.parse::<i64>().ok()? * 60)
        }
        _ => return None,
    };
    // days from 1970-01-01 to y-mo-d (Howard Hinnant's days_from_civil)
    let y = if mo <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se - offset)
}

/// An ISO time as this machine's local HH:MM, or "?".
fn local_hhmm(iso: Option<&str>) -> String {
    let Some(t) = iso.and_then(epoch) else { return "?".into() };
    let t = t as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`, which lives for the call
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return "?".into();
    }
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn iso_times() {
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2026-10-05T15:40:12Z"), Some(1_791_214_812));
        assert_eq!(epoch("2026-10-05T23:40:12.250+08:00"), Some(1_791_214_812));
        assert_eq!(epoch("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(epoch("not a time"), None);
        assert_eq!(epoch("2026-10-05T15:40:12+0800"), None);
    }

    fn hhmm(iso: Option<&str>) -> String {
        iso.and_then(epoch).map(|t| format!("{:02}:{:02}", (t / 3600) % 24, (t / 60) % 60)).unwrap_or("?".into())
    }

    #[test]
    fn nodes_read_as_mb_prints_them() {
        let nodes = json!([
            {"name": "studio-rs", "via": "stream", "version": "0.1.0", "online": true, "machine": "studio",
             "kinds": ["node_ping", "agent.wake"], "extensions": [{"id": "rota", "version": "0.5.1", "state": "on"}],
             "sessions": [{"handle": "scene", "thread": "thr_1229", "state": "idle", "state_since": "2026-10-05T15:40:12Z"}]},
            {"name": "nixos", "via": "http", "version": null, "online": false, "machine": "nixos",
             "last_seen_at": "2026-10-05T09:05:00Z", "kinds": []}
        ]);
        let got = node_lines(nodes.as_array().unwrap(), &hhmm);
        let want = [
            format!("{:<24} {:<6} {:<8} {:<20} on studio", "studio-rs", "stream", "0.1.0", "online since ?"),
            format!("{:<24} takes node_ping, agent.wake", ""),
            format!("{:<24} runs rota 0.5.1 (on)", ""),
            format!("{:<24} @scene #1229: idle since 15:40", ""),
            format!("{:<24} {:<6} {:<8} {:<20} on nixos", "nixos", "https", "?", "last seen 09:05"),
            format!("{:<24} takes everything else", ""),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn integrations_read_as_mb_prints_them() {
        let items = json!([
            {"name": "Spacesheep", "runs_in": "node", "state": "needs_sign_in"},
            {"name": "blender", "runs_in": "node", "state": "ready",
             "nodes": [{"machine": "studio", "state": "on", "version": "0.3.0", "via": "python"}, {"node": "x"}],
             "could_add": ["nixos"]},
            {"name": "Resolve", "runs_in": "node", "state": "ready", "nodes": []},
            {"name": "karpathy", "runs_in": "node", "state": "ready", "agents": ["cairn", "loupe"]},
            {"name": "GitHub", "runs_in": "core", "state": "ready"}
        ]);
        let got = integration_lines(items.as_array().unwrap());
        assert_eq!(
            got,
            [
                format!("{:<20} {:<10} ready", "blender", "node"),
                format!("{:<20} on studio: on (0.3.0), via python", ""),
                format!("{:<20} on x: ?", ""),
                format!("{:<20} could add on nixos", ""),
                format!("{:<20} {:<10} ready", "GitHub", "core"),
                format!("{:<20} {:<10} ready", "karpathy", "node"),
                format!("{:<20} on for @cairn, @loupe", ""),
                format!("{:<20} {:<10} ready", "Resolve", "node"),
                format!("{:<20} {:<10} needs_sign_in", "Spacesheep", "node"),
            ]
        );
    }
}
