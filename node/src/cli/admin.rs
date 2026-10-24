//! `pointman list`'s lines (MB-191): what core knows about the workspace's extensions, printed as `mb` printed them;
//! and times as this machine shows them.

use serde_json::Value;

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
pub(crate) fn local_hhmm(iso: Option<&str>) -> String {
    iso.and_then(epoch).map(hhmm).unwrap_or_else(|| "?".into())
}

/// A time (seconds since 1970) as HH:MM here.
pub(crate) fn hhmm(t: i64) -> String {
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
