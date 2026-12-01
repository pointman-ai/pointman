//! ConfigService (config_service.proto) as Python's core answers it: typed/config.py over server/person_config.py.
//! A person's settings are layers of dotted keys (app.toml, a kind's group, their own groups, one device); a device
//! reads them in that order, a later layer winning key by key.

use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

use crate::error::ApiError;
use crate::refs::{devices_of, Device};
use crate::{members, stamp, Call};

const BUILT_IN: [&str; 2] = ["mobile", "desktop"];

/// A person's kept layers, app.toml's (None) first: {on: {key: value}}.
type Layers = Vec<(Option<String>, Map<String, Value>)>;

/// A device's short name in addresses (pane_agents.slug): its name's words, less an owner's ("James's") and the
/// apps' own ("Pointman on this"): "James's iPhone" is `iphone`.
pub fn slug(name: &str) -> String {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z0-9]+(?:['’][a-z]+)?").unwrap());
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[wtp]\d{1,3}$").unwrap());
    let lower = name.to_lowercase();
    let words: Vec<String> = WORD
        .find_iter(&lower)
        .map(|m| m.as_str())
        .filter(|w| !["pointman", "on", "this", "the", "my"].contains(w) && !w.ends_with("'s") && !w.ends_with("’s"))
        .map(|w| w.replace(['\'', '’'], ""))
        .collect();
    let joined: String = words.join("-").chars().take(24).collect();
    let s = joined.trim_matches('-');
    let s = if s.is_empty() { "device" } else { s };
    if PLACE.is_match(s) {
        format!("d-{s}")
    } else {
        s.to_string()
    }
}

/// The layers a device or group reads, first to last (person_config.chain); None is app.toml.
fn chain(on: Option<&str>, groups: &[Value], known: &[Device]) -> Vec<Option<String>> {
    let Some(on) = on else { return vec![None] };
    let Some(device) = known.iter().find(|d| d.name == on) else {
        return vec![None, Some(on.into())];
    };
    let holding = groups.iter().filter(|g| g["devices"].as_array().is_some_and(|d| d.iter().any(|x| x == on)));
    [None, device.kind.clone()]
        .into_iter()
        .chain(holding.map(|g| g["name"].as_str().map(String::from)))
        .chain([Some(on.to_string())])
        .collect()
}

fn file_of(on: &Option<String>) -> String {
    on.as_ref().map_or("app.toml".into(), |on| format!("app.{on}.toml"))
}

/// GetConfig: the caller's settings as their device (or the group or device `on`) ends up with them.
pub async fn get_config(call: Call, req: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetConfigRequest = call.parse(req)?;
    if let Some(on) = &req.on {
        let n = on.chars().count();
        if !(1..=64).contains(&n) {
            let word = if n < 1 { "at least 1" } else { "at most 64" };
            return Err(call.violation("on", &format!("must be {word} characters")));
        }
    }
    let me = call.p.member_id;
    let known = devices_of(&call.db, me).await?;
    let device = known.iter().rev().find(|d| d.token_id == Some(call.p.token_id)).map(|d| d.name.clone());
    let row = call
        .db
        .query_opt(
            "SELECT pc.version, pc.config, pc.layers, pc.groups, pc.updated_at, m.handle FROM person_config pc \
             LEFT JOIN members m ON m.id = pc.updated_by WHERE pc.member_id = $1",
            &[&me],
        )
        .await?;
    let loads = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let (version, mut stored, groups, updated_at, by): (i64, Layers, Vec<Value>, _, _) = match &row {
        None => (0, vec![(None, Map::new())], vec![], None, None),
        Some(r) => {
            let app = loads(r.get(1)).and_then(|v| v.as_object().cloned()).unwrap_or_default();
            let mut layers = vec![(None, app)];
            if let Some(Value::Object(more)) = loads(r.get(2)) {
                layers.extend(more.into_iter().map(|(k, v)| (Some(k), v.as_object().cloned().unwrap_or_default())));
            }
            let groups = loads(r.get(3)).and_then(|v| v.as_array().cloned()).unwrap_or_default();
            (r.get(0), layers, groups, Some(r.get::<_, f64>(4)), r.get::<_, Option<String>>(5))
        }
    };
    let view = match &req.on {
        Some(on) => Some(check_on(on, &groups, &known)?),
        None => device.clone(),
    };
    let (mut values, mut sources) = (Map::new(), Map::new());
    for layer in chain(view.as_deref(), &groups, &known) {
        if let Some((_, kept)) = stored.iter().find(|(on, _)| *on == layer) {
            for (k, v) in kept {
                values.insert(k.clone(), v.clone());
                sources.insert(k.clone(), file_of(&layer).into());
            }
        }
    }
    let (ids, summaries) = members(&call, by.iter().map(String::as_str)).await?;
    let mut config = json!({
        "version": version,
        "values": values,
        "sources": sources,
        "groups": groups.iter().map(|g| json!({
            "name": g["name"],
            "devices": g["devices"].as_array().into_iter().flatten().map(|d| json!({"name": d})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    if req.layers {
        stored.retain(|(on, v)| on.is_none() || !v.is_empty());
        config["layers"] =
            stored.into_iter().map(|(on, values)| json!({"on": on, "values": values})).collect::<Vec<_>>().into();
        config["devices"] = known
            .iter()
            .map(|d| {
                let kind =
                    d.kind.as_deref().filter(|k| BUILT_IN.contains(k)).map(|k| format!("KIND_{}", k.to_uppercase()));
                json!({"name": d.name, "kind": kind})
            })
            .collect::<Vec<_>>()
            .into();
    }
    if let Some(device) = device {
        config["device"] = json!({"name": device});
    }
    if let Some(at) = updated_at {
        config["updatedAt"] = stamp(at).into();
    }
    if let Some(id) = by.and_then(|h| ids.get(&h).cloned()) {
        config["updatedBy"] = json!({"id": id});
    }
    call.answer::<pointman_types::pb::GetConfigResponse>(json!({"config": config, "linked": {"members": summaries}}))
}

/// `on` as a layer the person has: a built-in group, one of theirs, or a device of theirs (person_config.check_on).
fn check_on(on: &str, groups: &[Value], known: &[Device]) -> Result<String, ApiError> {
    let theirs: Vec<&str> = BUILT_IN
        .into_iter()
        .chain(groups.iter().filter_map(|g| g["name"].as_str()))
        .chain(known.iter().map(|d| d.name.as_str()))
        .collect();
    if theirs.contains(&on) {
        return Ok(on.to_string());
    }
    Err(ApiError::bad(format!("on: there's no group or device called '{on}' (yours: {})", theirs.join(", "))))
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slugs_as_python_makes_them() {
        assert_eq!(slug("James's iPhone"), "iphone");
        assert_eq!(slug("Pointman on this iPad"), "ipad");
        assert_eq!(slug("The"), "device");
        assert_eq!(slug("w1"), "d-w1");
        assert_eq!(slug("James’s MacBook Air"), "macbook-air");
    }
}
