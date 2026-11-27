//! The machine's Claude accounts, checked before anything goes missing (#board-eng [7940]: every session
//! on mac-m4's own login, a Team plan's, had its board channel turned off by its org's policy, and agents'
//! posts went unheard).
//!
//! - **Its own login** (`claude auth status --json`, asked once a check with harnesses.rs's): signed in, on
//!   which plan (`subscriptionType`) and org (`orgName`). On a Team or Enterprise plan the org decides whether
//!   channels work, so the newest channel log of a session on this login says whether they do
//!   (claude_logs.rs): `account/default` fails with the fix when the org's policy turned them off.
//! - **Rota's accounts:** rota (another repo) reports each as its own part, and says in its `rota.accounts`
//!   event which were refused (`needs_auth`) or are out of room (a `status` that isn't `allowed…`): those
//!   become records, `accounts/<label>/auth` and `accounts/<label>/usage`. Whether a rota account's org allows
//!   channels can't be asked from here (`claude auth status` with an account's token names no org or plan).

use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use super::common::Part;
use crate::claude_logs::{Evidence, Heard};

/// Where an org's Owner turns channels on (Claude Code's channels docs, "Enable channels for your organization").
pub const CHANNELS_URL: &str = "https://claude.ai/admin-settings/claude-code";
/// How far back channel logs count: an older session says little about the org's policy now.
pub const EVIDENCE_DAYS: u64 = 14;
/// The most channel logs read in a check, newest first.
pub const EVIDENCE_FILES: usize = 40;

/// The machine's own login, as `claude auth status --json` says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Login {
    pub logged_in: bool,
    pub method: Option<String>,
    pub email: Option<String>,
    pub org: Option<String>,
    pub plan: Option<String>,
}

impl Login {
    /// What `claude auth status --json` printed; None when it isn't its JSON. Nothing printed is signed out.
    pub fn parse(out: &str) -> Option<Login> {
        let out = out.trim();
        if out.is_empty() {
            return Some(Login::default());
        }
        let v: Value = serde_json::from_str(out).ok()?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_string);
        Some(Login {
            logged_in: v.get("loggedIn") == Some(&Value::Bool(true)),
            method: s("authMethod"),
            email: s("email"),
            org: s("orgName"),
            plan: s("subscriptionType"),
        })
    }

    /// Its org decides whether channels work (Team and Enterprise plans); Pro and Max skip the check.
    pub fn org_decides(&self) -> bool {
        matches!(self.plan.as_deref(), Some("team" | "enterprise"))
    }

    fn org_name(&self) -> String {
        self.org.clone().unwrap_or_else(|| "its org".into())
    }
}

/// Since when channel logs count.
pub fn evidence_since() -> SystemTime {
    SystemTime::now() - Duration::from_secs(EVIDENCE_DAYS * 86_400)
}

/// `account/default`: the machine's own login, and whether its org lets channels through. None when claude
/// isn't here or couldn't say.
pub fn default_part(login: Option<&Login>, heard: Option<&Evidence>, machine: &str) -> Option<Part> {
    let login = login?;
    let name = match (&login.email, &login.org) {
        (Some(e), Some(o)) => format!("Claude: {e} ({o})"),
        (Some(e), None) => format!("Claude: {e}"),
        _ => "Claude: this machine's login".into(),
    };
    let p = Part::new("account/default", "account").name(name).version(login.plan.clone());
    if !login.logged_in {
        // harness/claude asks for the sign-in itself
        return Some(p.state("unknown").why(Some(format!("not signed in on {machine}"))));
    }
    if !login.org_decides() {
        return Some(
            p.why(Some(format!("{} plan: channels need no org setting", login.plan.as_deref().unwrap_or("this")))),
        );
    }
    Some(match heard.map(|e| &e.heard) {
        Some(h) if h.org_policy() => p.state("failing").why(Some(channels_off(login))),
        Some(Heard::Registered) => p.why(Some(format!("channels on for {}", login.org_name()))),
        _ => p
            .state("unknown")
            .why(Some(format!("{} decides whether channels work, and no session here has said yet", login.org_name()))),
    })
}

fn channels_off(login: &Login) -> String {
    format!(
        "channels are off for {}: agents' sessions on this login don't hear the board (an Owner turns them on in \
         Organization settings › Claude Code › Channels)",
        login.org_name()
    )
}

/// The record (needs.rs's `Need`, as `NeedIn`) for channels off on this machine's login, keyed
/// `accounts/default/channels`; None when they aren't.
pub fn default_need(login: Option<&Login>, heard: Option<&Evidence>, machine: &str) -> Option<(String, Value)> {
    let login = login.filter(|l| l.logged_in && l.org_decides())?;
    if !heard.is_some_and(|e| e.heard.org_policy()) {
        return None;
    }
    let org = login.org_name();
    let who = login.email.as_deref().map(|e| format!(" ({e})")).unwrap_or_default();
    let msg = format!(
        "{machine}'s Claude login{who} is on {org}'s {} plan, whose policy turns channels off, so agents' sessions there \
         don't hear the board as posts arrive. An Owner of {org} turns them on in Organization settings › Claude Code › \
         Channels (or sets channelsEnabled: true in managed settings); until then Pointman wakes them the slower way.",
        login.plan.as_deref().unwrap_or("Team")
    );
    Some((
        "accounts/default/channels".into(),
        json!({"key": "accounts/default/channels", "state": "blocked", "kind": "setup", "app": "claude-code",
               "title": format!("Channels are off for {org}"), "msg": msg,
               "actions": [{"title": "Open Claude Code settings", "type": "link", "url": CHANNELS_URL}]}),
    ))
}

/// Records from rota's latest `rota.accounts` event (its `accounts`, each `{label, id, needs_auth, status,
/// line, …}`): `accounts/<id>/auth` for one whose token was refused, `accounts/<id>/usage` for one out of room.
pub fn rota_needs(event: &Value, machine: &str) -> Vec<(String, Value)> {
    let mut out = vec![];
    for a in event.get("accounts").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = a.get("id").and_then(Value::as_str).filter(|i| key_segment(i)) else { continue };
        let label = a.get("label").and_then(Value::as_str).unwrap_or(id);
        let line = a.get("line").and_then(Value::as_str).unwrap_or_default();
        if a.get("needs_auth") == Some(&Value::Bool(true)) {
            let key = format!("accounts/{id}/auth");
            out.push((
                key.clone(),
                json!({"key": key, "state": "blocked", "kind": "auth", "app": "rota",
                       "title": format!("Sign {label} in again on {machine}"),
                       "msg": format!("Claude refused {label}'s token on {machine}, so rota starts no runs on it. On {machine}: \
                                       `claude setup-token` signed in as that account, then `rota add {id}` with the token."),
                       "actions": []}),
            ));
        }
        let status = a.get("status").and_then(Value::as_str).unwrap_or_default();
        if !status.is_empty() && !status.starts_with("allowed") {
            let key = format!("accounts/{id}/usage");
            out.push((
                key.clone(),
                json!({"key": key, "state": "error", "kind": "limit", "app": "rota",
                       "title": format!("{label} is out of room on {machine}"),
                       "msg": if line.is_empty() { format!("Claude says {label} is {status}: runs go to rota's other accounts.") }
                              else { format!("{label}: {line}. Runs go to rota's other accounts until it resets.") },
                       "actions": []}),
            ));
        }
    }
    out
}

/// A key's segment as OSC 7501 has them: `[A-Za-z0-9_.+-]{1,32}`.
fn key_segment(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || "_.+-".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    // as Claude Code 2.1.284 prints it on a Team plan (email and org changed)
    const TEAM: &str = r#"{"loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty", "email": "j@acme.ai",
        "orgId": "x", "orgName": "Acme AI", "subscriptionType": "team"}"#;
    const MAX: &str =
        r#"{"loggedIn": true, "authMethod": "claude.ai", "email": "j@me.com", "subscriptionType": "max"}"#;
    // with CLAUDE_CODE_OAUTH_TOKEN set (any token, even a wrong one): no email, org or plan
    const TOKEN: &str = r#"{"loggedIn": true, "authMethod": "oauth_token", "apiProvider": "firstParty"}"#;

    fn evidence(heard: Heard) -> Evidence {
        Evidence {
            heard,
            at: "2026-10-12T00:55:58.100Z".into(),
            session_id: Some("s1".into()),
            cwd: None,
            server: "pointman-agent-channel".into(),
        }
    }

    fn org_policy() -> Evidence {
        evidence(Heard::Skipped(
            "channels not enabled by org policy (set channelsEnabled: true in managed settings)".into(),
        ))
    }

    #[test]
    fn a_login_as_claude_says_it() {
        let team = Login::parse(TEAM).unwrap();
        assert_eq!(
            (team.org.as_deref(), team.plan.as_deref(), team.org_decides()),
            (Some("Acme AI"), Some("team"), true)
        );
        assert!(!Login::parse(MAX).unwrap().org_decides());
        let token = Login::parse(TOKEN).unwrap();
        assert!(token.logged_in && token.org.is_none() && !token.org_decides());
        assert_eq!(Login::parse(""), Some(Login::default()));
        assert_eq!(Login::parse("not json"), None);
    }

    #[test]
    fn channels_off_by_the_org_fail_the_login_s_part_with_the_fix() {
        let team = Login::parse(TEAM).unwrap();
        let p = default_part(Some(&team), Some(&org_policy()), "studio").unwrap();
        assert_eq!((p.id.as_str(), p.kind.as_str(), p.state.as_str()), ("account/default", "account", "failing"));
        assert!(p.needs.is_empty(), "no fix the node can run: the record says what to do");
        assert_eq!(p.name.as_deref(), Some("Claude: j@acme.ai (Acme AI)"));
        assert!(p.why.as_deref().unwrap().starts_with("channels are off for Acme AI"), "{:?}", p.why);
        let (key, need) = default_need(Some(&team), Some(&org_policy()), "studio").unwrap();
        assert_eq!(key, "accounts/default/channels");
        assert_eq!((need["state"].as_str(), need["kind"].as_str()), (Some("blocked"), Some("setup")));
        assert_eq!(need["title"], "Channels are off for Acme AI");
        assert_eq!(need["actions"][0]["url"], CHANNELS_URL);
        assert!(need["msg"].as_str().unwrap().contains("Organization settings › Claude Code › Channels"));
        // heard, and the part is fine; nothing to raise
        let on = default_part(Some(&team), Some(&evidence(Heard::Registered)), "studio").unwrap();
        assert_eq!((on.state.as_str(), on.why.as_deref()), ("ok", Some("channels on for Acme AI")));
        assert_eq!(default_need(Some(&team), Some(&evidence(Heard::Registered)), "studio"), None);
        // a session started without --channels says nothing of the org
        let listed = evidence(Heard::Skipped("server pointman-channel not in --channels list for this session".into()));
        assert_eq!(default_part(Some(&team), Some(&listed), "studio").unwrap().state, "unknown");
        assert_eq!(default_need(Some(&team), Some(&listed), "studio"), None);
        assert_eq!(default_part(Some(&team), None, "studio").unwrap().state, "unknown");
    }

    #[test]
    fn a_plan_without_an_org_or_no_login() {
        let max = Login::parse(MAX).unwrap();
        assert_eq!(default_part(Some(&max), Some(&org_policy()), "studio").unwrap().state, "ok");
        assert_eq!(default_need(Some(&max), Some(&org_policy()), "studio"), None);
        let out = default_part(Some(&Login::default()), None, "studio").unwrap();
        assert_eq!((out.state.as_str(), out.why.as_deref()), ("unknown", Some("not signed in on studio")));
        assert_eq!(default_part(None, None, "studio"), None);
    }

    #[test]
    fn rota_s_refused_and_full_accounts_are_records() {
        // rota.accounts as rota 0.11 sends it (its summary)
        let event = json!({"current": "work", "accounts": [
            {"label": "default", "id": "default", "own_login": true, "used": 40.0, "status": "allowed",
             "line": "5h 40% · week 20% · runs start here"},
            {"label": "work", "id": "work", "used": 100.0, "status": "rejected",
             "line": "5h 100% (resets 14:30) · week 61%"},
            {"label": "old", "id": "old", "needs_auth": true, "line": "its token was refused"},
            {"label": "warned", "id": "warned", "status": "allowed_warning"},
            {"label": "odd", "id": "bad/id", "needs_auth": true}]});
        let got = rota_needs(&event, "studio");
        let keys: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["accounts/work/usage", "accounts/old/auth"]);
        assert_eq!((got[0].1["state"].as_str(), got[0].1["app"].as_str()), (Some("error"), Some("rota")));
        assert!(got[0].1["msg"].as_str().unwrap().contains("resets 14:30"));
        assert_eq!((got[1].1["state"].as_str(), got[1].1["kind"].as_str()), (Some("blocked"), Some("auth")));
        assert!(rota_needs(&json!({}), "studio").is_empty());
    }
}
