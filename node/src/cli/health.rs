//! `pointman health [show|check|fix]`: what each node runs that needs something (core's
//! node_health.py), as `mb health` shows it. `show` lists it in a line per node; `check` asks the
//! nodes to look again; `fix` updates, restarts or signs in, one job each. It asks core as its person, once
//! they approve it on their device.

use anyhow::Result;
use serde_json::{json, Value};

use super::api::{self, Card, Core};

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Action {
    Show,
    Check,
    Fix,
}

pub struct Args<'a> {
    pub action: Action,
    pub machine: Option<&'a str>,
    pub part: Option<&'a str>,
    pub what: Option<&'a str>,
    pub force: bool,
    pub all: bool,
}

/// What `action` puts on the card your device approves.
pub fn card(action: Action, machine: Option<&str>) -> Card {
    let on = machine.map(|m| format!("on {m}")).unwrap_or_else(|| "on every node".into());
    match action {
        Action::Show => {
            Card::new(format!("Read what needs something {on}"), 1).route("GET", "/v1/workspaces/{ws}/health")
        }
        Action::Check => Card::new(format!("Ask the nodes to check again ({on})"), 1)
            .route("POST", "/v1/workspaces/{ws}/health/check"),
        Action::Fix => Card::new(format!("Fix what needs it {on}: update, restart or sign in"), 2)
            .route("GET", "/v1/workspaces/{ws}/health")
            .route("POST", "/v1/workspaces/{ws}/health/fix"),
    }
}

pub fn run(core: &Core, a: Args) -> Result<()> {
    let ws = api::workspace(core)?;
    if a.action == Action::Check {
        let jobs = core.post(&format!("/v1/workspaces/{ws}/health/check"), &json!({"machine": a.machine}))?;
        let names: Vec<&str> = list(&jobs).iter().filter_map(|j| j["machine"].as_str()).collect();
        if names.is_empty() {
            println!("no node has reported yet");
        } else {
            println!("asked {} node(s) to check: {}", names.len(), names.join(", "));
        }
        return Ok(());
    }
    let mut query = vec![];
    if let Some(m) = a.machine {
        query.push(format!("machine={}", encode(m)));
    }
    if a.all {
        query.push("all=true".into());
    }
    let q = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
    let nodes = core.get(&format!("/v1/workspaces/{ws}/health{q}"))?;
    if a.action == Action::Fix {
        let items = fix_items(list(&nodes), a.part, a.what, a.force);
        if items.is_empty() {
            println!("nothing to fix{}", a.machine.map(|m| format!(" on {m}")).unwrap_or_default());
            return Ok(());
        }
        let jobs = core.post(&format!("/v1/workspaces/{ws}/health/fix"), &json!({"items": items}))?;
        for j in list(&jobs) {
            println!("{}: {} {} ({})", s(&j["machine"]), s(&j["action"]), s(&j["part"]), plain(&j["job"]));
        }
        println!("follow them with `pointman nodes`, or in the apps (Machines)");
        return Ok(());
    }
    for n in list(&nodes) {
        println!("{}", s(&n["summary"]));
        if a.all {
            for p in list(&n["parts"]) {
                println!("{}", part_line(p));
            }
        }
    }
    if list(&nodes).is_empty() {
        println!("no node has reported its health yet");
    }
    Ok(())
}

/// What `fix` asks for: each part's needs (or the one part's, or only the one action).
fn fix_items(nodes: &[Value], part: Option<&str>, what: Option<&str>, force: bool) -> Vec<Value> {
    let mut out = vec![];
    for n in nodes {
        for p in list(&n["parts"]) {
            if part.is_some_and(|x| p["id"] != x) {
                continue;
            }
            for need in list(&p["needs"]).iter().filter_map(Value::as_str) {
                if what.is_none_or(|w| w == need) {
                    out.push(json!({"machine": n["machine"], "part": p["id"], "action": need, "force": force}));
                }
            }
        }
    }
    out
}

/// A part, as `mb health --all` lists it: id, state, version (→ the latest), what it needs, and a newer version of a
/// profile that waits for an owner's OK (`pending`, AP6, MB-404), which needs nothing of the node yet.
fn part_line(p: &Value) -> String {
    let mut v = s(&p["version"]).to_string();
    let latest = s(&p["latest"]);
    if !latest.is_empty() && latest != v {
        v = format!("{v} → {latest}");
    }
    let mut needs: Vec<String> = list(&p["needs"]).iter().filter_map(Value::as_str).map(str::to_string).collect();
    if !s(&p["pending"]).is_empty() {
        needs.push(format!("update waits for approval ({})", s(&p["pending"])));
    }
    format!("  {:<36} {:<8} {:<24} {}", s(&p["id"]), s(&p["state"]), v, needs.join(", "))
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// A value as Python's f-strings print it: a string without its quotes.
fn plain(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

/// A query value: letters, digits and `-._~` as they are, the rest %-encoded.
pub fn encode(v: &str) -> String {
    v.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes() -> Vec<Value> {
        serde_json::from_value(json!([
            {"machine": "studio", "parts": [
                {"id": "client/claude", "needs": ["update"]},
                {"id": "mcp/linear", "needs": ["auth", "restart"]},
                {"id": "node", "needs": []}]},
            {"machine": "nixos", "parts": [{"id": "client/claude", "needs": ["update"]}]}]))
        .unwrap()
    }

    #[test]
    fn fixes_what_each_part_needs() {
        let all = fix_items(&nodes(), None, None, false);
        assert_eq!(all.len(), 4);
        assert_eq!(all[1], json!({"machine": "studio", "part": "mcp/linear", "action": "auth", "force": false}));
        let one = fix_items(&nodes(), Some("mcp/linear"), Some("restart"), true);
        assert_eq!(one, vec![json!({"machine": "studio", "part": "mcp/linear", "action": "restart", "force": true})]);
        assert_eq!(fix_items(&nodes(), None, Some("update"), false).len(), 2);
    }

    #[test]
    fn lines_and_queries() {
        let p =
            json!({"id": "client/claude", "state": "ok", "version": "2.1.0", "latest": "2.1.3", "needs": ["update"]});
        assert!(part_line(&p).contains("2.1.0 → 2.1.3"));
        assert!(part_line(&p).ends_with("update"));
        // a profile's newer version that waits for an owner's OK (AP6, MB-404): core's `pending`, no need of the node
        let held = json!({"id": "extension/loupe", "kind": "profile", "state": "ok", "version": "0.3.0",
                          "latest": "0.3.0", "pending": "0.4.0", "needs": []});
        let line = part_line(&held);
        assert!(line.contains(" 0.3.0 ") && !line.contains('→'), "{line}");
        assert!(line.ends_with("  update waits for approval (0.4.0)"), "{line}");
        let both = json!({"id": "extension/loupe", "version": "0.2.0", "latest": "0.3.0", "pending": "0.4.0",
                          "needs": ["update"]});
        assert!(part_line(&both).contains("0.2.0 → 0.3.0"), "{}", part_line(&both));
        assert!(part_line(&both).ends_with("update, update waits for approval (0.4.0)"), "{}", part_line(&both));
        assert_eq!(encode("M4 Max/mac"), "M4%20Max%2Fmac");
    }
}
