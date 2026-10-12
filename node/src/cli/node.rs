//! What `pointman status` reads from core about this machine's node (MB-191).

use serde_json::Value;

/// Core, and each node it knows, as `mb status` printed them (`pointman status`'s lines).
pub(crate) fn lines(s: &Value, server: &str, now: f64) -> Vec<String> {
    let c = &s["counts"];
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    let mut out = vec![
        format!("server {server}  v{}  storage={}", text(&s["server"]["version"]), text(&s["server"]["storage"])),
        format!(
            "  {} assets, {} versions, {:.2} GB, {} open notes, {} open requests",
            n(&c["assets"]),
            n(&c["versions"]),
            c["stored_bytes"].as_f64().unwrap_or(0.0) / 1e9,
            n(&c["open_notes"]),
            n(&c["open_requests"])
        ),
    ];
    for a in s["agents"].as_array().into_iter().flatten() {
        let ago = now - a["last_seen"].as_f64().unwrap_or(now);
        let q = &a["info"]["queue"];
        out.push(format!(
            "agent {}: {} ({ago:.0}s ago), {} queued, {} settling, {} failed",
            text(&a["name"]),
            if a["online"] == true { "online" } else { "offline" },
            n(&q["queued"]),
            n(&q["waiting"]),
            n(&q["failed"])
        ));
        for job in q["active"].as_array().into_iter().flatten() {
            let prog = job["progress"].as_f64().map(|p| format!(" {:.0}%", p * 100.0)).unwrap_or_default();
            out.push(format!("  working on {}: {}{prog}", text(&job["path"]), text(&job["stage"])));
        }
        let r = &a["info"]["resolve"];
        if r["connected"] == true {
            out.push(format!(
                "  Resolve: {} / {} on the {} page",
                text(&r["project"]),
                text(&r["timeline"]["name"]),
                text(&r["page"])
            ));
        } else {
            let why = r["reason"].as_str().unwrap_or("not connected");
            out.push(format!("  Resolve: {why}"));
        }
    }
    out
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_reads_as_mb_prints_it() {
        let s = json!({
        "server": {"version": "0.1.0", "storage": "s3"},
        "counts": {"assets": 12, "versions": 30, "stored_bytes": 2_500_000_000u64, "open_notes": 1, "open_requests": 0},
        "agents": [
            {"name": "studio", "online": true, "last_seen": 990.0, "info": {
                "queue": {"queued": 2, "waiting": 1, "failed": 0,
                          "active": [{"path": "raw/a.mov", "stage": "upload", "progress": 0.5}]},
                "resolve": {"connected": true, "project": "Ep 12", "timeline": {"name": "main"}, "page": "edit"}}},
            {"name": "nixos", "online": false, "last_seen": 400.0, "info": {}}
        ]});
        let got = lines(&s, "https://board.example", 1000.0);
        assert_eq!(
            got,
            [
                "server https://board.example  v0.1.0  storage=s3",
                "  12 assets, 30 versions, 2.50 GB, 1 open notes, 0 open requests",
                "agent studio: online (10s ago), 2 queued, 1 settling, 0 failed",
                "  working on raw/a.mov: upload 50%",
                "  Resolve: Ep 12 / main on the edit page",
                "agent nixos: offline (600s ago), 0 queued, 0 settling, 0 failed",
                "  Resolve: not connected",
            ]
        );
    }
}
