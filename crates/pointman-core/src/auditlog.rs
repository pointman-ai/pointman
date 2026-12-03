//! AuditEventService (workspaces_service.proto) as Python's core answers it: typed/workspaces.py `ListAuditEvents` over
//! v1/people.py `list_audit`. Who did what, newest first, for a workspace's owners and admins; each row's target, which
//! the audit keeps as text, as the ObjectRef it names.

use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use buffa_descriptor::{FieldKind, SingularKind};
use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::workspace::{invalid, rules};
use crate::Call;

/// An action whose target the audit keeps by name: the kind it names (typed/workspaces.py TARGET_NAMED).
const TARGET_NAMED: [(&str, &str); 5] = [
    ("machine", "machine"),
    ("node", "machine"),
    ("extension", "extension"),
    ("secret", "secret"),
    ("project", "project"),
];

/// ObjectRef's field for each kind's id prefix (typed/workspaces.py `target_fields`): its JSON name, and whether its
/// Ref has a name.
fn target_fields() -> &'static HashMap<String, (String, bool)> {
    static FIELDS: OnceLock<HashMap<String, (String, bool)>> = OnceLock::new();
    FIELDS.get_or_init(|| {
        let pool = pointman_types::pool();
        let mut out = HashMap::new();
        let Some(object) = pool.message_by_name("pointman.v1.ObjectRef") else { return out };
        for f in object.fields() {
            let FieldKind::Singular(SingularKind::Message(i)) = f.kind() else { continue };
            let inner = pool.message(i);
            let named = inner.fields().iter().any(|g| g.name() == "name");
            let prefix = inner.options().and_then(|o| pointman_client::doors::option(pool, o, "pointman.v1.id_prefix"));
            if let Some(buffa_descriptor::reflect::Value::String(p)) = prefix {
                if !p.is_empty() {
                    out.insert(p, (f.json_name().to_string(), named));
                }
            }
            out.entry(format!("field:{}", f.name())).or_insert((f.json_name().to_string(), named));
        }
        out
    })
}

/// typed/workspaces.py `target_pb`: an audit row's target (an id, @handle, member:N, or a name its action's kind
/// says) as an ObjectRef; None for text no Ref names.
fn target(action: &str, target: &str) -> Result<Option<Value>, ApiError> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-z]+)_[1-9][0-9]*$").unwrap());
    static REPO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w.-]+/[\w.-]+$").unwrap());
    let fields = target_fields();
    if let Some(handle) = target.strip_prefix('@') {
        return Ok(Some(json!({"member": {"name": handle}})));
    }
    if let Some(n) = target.strip_prefix("member:").filter(|n| !n.is_empty() && n.chars().all(char::is_numeric)) {
        if !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ApiError::to_python("an audit target with a digit past ASCII"));
        }
        return Ok(Some(json!({"member": {"id": format!("mem_{n}")}})));
    }
    if let Some((field, _)) = ID.captures(target).and_then(|m| fields.get(&m[1])) {
        return Ok(Some(json!({field.as_str(): {"id": target}})));
    }
    if action.starts_with("github.") && REPO.is_match(target) {
        return Ok(Some(json!({"url": format!("https://github.com/{target}")})));
    }
    let kind = action.split('.').next().unwrap_or("");
    let Some((_, field)) = TARGET_NAMED.iter().find(|(k, _)| *k == kind) else { return Ok(None) };
    let Some((json_name, named)) = fields.get(&format!("field:{field}")) else { return Ok(None) };
    let half = if *named { "name" } else { "id" };
    Ok(Some(json!({json_name.as_str(): {half: target}})))
}

/// A detail's numbers as a Struct keeps them: within ±2^53, else Python's float writes them otherwise.
pub(crate) fn struct_safe(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64().is_some_and(|f| f.abs() <= 9_007_199_254_740_992.0),
        Value::Array(a) => a.iter().all(struct_safe),
        Value::Object(o) => o.values().all(struct_safe),
        _ => true,
    }
}

/// ListAuditEvents: the audit, newest first; `after` is the `next` of the page before (`cur_<id>`).
pub async fn list_audit_events(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListAuditEventsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let limit = req.page.limit.unwrap_or(100);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: 1 to 500"));
    }
    if !["owner", "admin"].contains(&w.role.as_str()) {
        return Err(ApiError::forbidden("the audit is for the workspace's owners and admins"));
    }
    // a page.after that isn't cur_<digits> lists from the newest, as does cur_0
    let before = match req.page.after.as_deref().and_then(|a| a.strip_prefix("cur_")) {
        Some(n) if !n.is_empty() && n.chars().all(char::is_numeric) => {
            if !n.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ApiError::to_python("page.after with a digit past ASCII"));
            }
            n.parse::<i64>().map_err(|_| ApiError::to_python("page.after past 64 bits"))?
        }
        _ => 0,
    };
    let more = i64::from(limit) + 1;
    let rows = call
        .db
        .query(
            "SELECT a.id, a.at, m.id, a.token_kind, a.token_id, a.action, a.target, a.detail FROM audit a \
             LEFT JOIN members m ON m.id = a.member_id WHERE a.workspace_id = $1 AND ($2::bigint = 0 OR a.id < $2) \
             ORDER BY a.id DESC LIMIT $3",
            &[&w.id, &before, &more],
        )
        .await?;
    let limit = limit as usize;
    let mut events = vec![];
    for r in rows.iter().take(limit) {
        let (kind, action, text): (Option<String>, String, String) = (r.get(3), r.get(5), r.get(6));
        let mut e = json!({"at": crate::stamp(r.get(1)), "action": action});
        let by_kind = match kind.as_deref() {
            Some("app") => Some("TOKEN_KIND_APP"),
            Some("node") => Some("TOKEN_KIND_NODE"),
            Some("agent") => Some("TOKEN_KIND_AGENT"),
            Some("read") => Some("TOKEN_KIND_READ"),
            _ => None,
        };
        if let Some(k) = by_kind {
            e["byKind"] = k.into();
        }
        if !text.is_empty() {
            if let Some(t) = target(&action, &text)? {
                // the halves only Python's refs fill: a workspace's slug, a secret's name or id
                if t.get("workspace").is_some() || t.get("secret").is_some() {
                    return Err(ApiError::to_python("an audit target that's a workspace or a secret"));
                }
                e["target"] = t;
            }
        }
        if let Some(by) = r.get::<_, Option<i64>>(2) {
            e["by"] = json!({"id": format!("mem_{by}")});
        }
        if let (Some("app"), Some(app)) = (kind.as_deref(), r.get::<_, Option<i64>>(4)) {
            e["app"] = json!({"id": format!("app_{app}")});
        }
        match r.get::<_, Option<String>>(7).map(|d| serde_json::from_str::<Value>(&d)) {
            None | Some(Ok(Value::Null)) => {}
            Some(Ok(Value::Object(d))) if d.is_empty() => {}
            Some(Ok(d @ Value::Object(_))) if struct_safe(&d) => e["detail"] = d,
            _ => return Err(ApiError::to_python("an audit detail a Struct holds otherwise")),
        }
        events.push(e);
    }
    let held: Vec<(&Value, &str)> = events.iter().map(|e| (e, "pointman.v1.AuditEvent")).collect();
    let cards = linked(&call, &w, &held).await?;
    let mut out = json!({"auditEvents": events, "linked": cards});
    if rows.len() > limit {
        out["page"] = json!({"next": format!("cur_{}", rows[limit - 1].get::<_, i64>(0))});
    }
    call.answer::<pointman_types::pb::ListAuditEventsResponse>(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_audit_target_is_the_ref_python_makes() {
        let t = |a: &str, x: &str| target(a, x).unwrap();
        assert_eq!(t("post.edit", "post_1803"), Some(json!({"post": {"id": "post_1803"}})));
        assert_eq!(t("agent.spawn", "@atlas"), Some(json!({"member": {"name": "atlas"}})));
        assert_eq!(t("member.role", "member:7"), Some(json!({"member": {"id": "mem_7"}})));
        assert_eq!(t("machine.approve", "mac-m4"), Some(json!({"machine": {"name": "mac-m4"}})));
        assert_eq!(
            t("github.follow", "pointman-ai/pointman"),
            Some(json!({"url": "https://github.com/pointman-ai/pointman"}))
        );
        assert_eq!(t("token.create", "my token"), None);
        assert_eq!(t("post.edit", "post_0"), None);
    }
}
