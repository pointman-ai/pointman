//! LaunchService (launch_service.proto) as typed/launch.py answers it: an app's first screen in one answer, the events
//! cursor read first, each part its own call's answer and only for that call's callers. A part whose call this core
//! answers (`CALLS`) runs here with the request launch.py builds; the rest go to Python's core as one GetLaunch for
//! just them, merged in. A part that fails is named in `errors`, never costing the others.

use std::collections::HashMap;
use std::sync::LazyLock;

use axum::http::Method;
use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::workspace::{invalid, rules};
use crate::{python, quote, Call, Timed, CALLS};

/// Each part, by its number (Launch.Part, from 1): its name, its field and the call that makes it.
const PARTS: [(&str, &str, &str, &str); 19] = [
    ("ME", "me", "MeService", "GetMe"),
    ("MEMBERS", "members", "MemberService", "ListMembers"),
    ("AGENTS", "agents", "AgentService", "ListAgents"),
    ("CHANNELS", "channels", "ChannelService", "ListChannels"),
    ("NEEDS_YOU", "needsYou", "NeedsYouService", "ListNeedsYou"),
    ("INBOX", "inbox", "InboxService", "ListInbox"),
    ("RUNS", "runs", "RunService", "ListRuns"),
    ("CLOSED", "closed", "TaskService", "ListTasks"),
    ("NODES", "nodes", "NodeService", "ListNodes"),
    ("STATUS", "status", "WorkspaceService", "GetWorkspaceStatus"),
    ("MACHINES", "machines", "MachineService", "ListMachines"),
    ("CONFIG", "config", "ConfigService", "GetConfig"),
    ("THEMES", "themesVersion", "ThemeService", "ListThemes"),
    ("LAYOUT", "layout", "PaneLayoutService", "GetPaneLayout"),
    ("DOCS", "docs", "DocService", "ListDocs"),
    ("EXTENSIONS", "extensions", "ExtensionService", "ListExtensions"),
    ("PROJECTS", "projects", "ProjectService", "ListProjects"),
    ("TODAY", "today", "TodayService", "GetToday"),
    ("ASKED", "asked", "NeedsYouService", "ListAsked"),
];

/// Each call's callers, as its door says (launch.py `callers`): {"MeService.GetMe": ["people", "agents", "nodes"]}.
static CALLERS: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
    let doors = pointman_client::doors::doors(pointman_types::pool());
    doors
        .iter()
        .flat_map(|s| s.methods.iter().map(|m| (format!("{}.{}", s.service, m.method), m.callers.clone())))
        .collect()
});

/// A part's request, as launch.py `calls` builds it; None: not this time (closed tasks without `since`, Today without
/// `tz`).
fn request(n: usize, given: &Value) -> Option<Value> {
    let (w, since, tz) = (&given["workspace"], given.get("since"), given.get("tz"));
    let page = |limit: i64| json!({"limit": limit});
    let mut out = match PARTS[n - 1].0 {
        "ME" | "CONFIG" => json!({}),
        "MEMBERS" => json!({"workspace": w, "page": page(500)}),
        "AGENTS" | "NODES" | "MACHINES" | "EXTENSIONS" => json!({"workspace": w, "page": page(200)}),
        "INBOX" => json!({"workspace": w, "since": since, "page": page(if since.is_some() { 200 } else { 100 })}),
        "RUNS" => json!({"workspace": w, "active": since.is_none(), "since": since, "page": page(100)}),
        "CLOSED" => json!({"workspace": w, "category": "CATEGORY_DONE", "closedSince": since?, "page": page(500)}),
        "PROJECTS" => json!({"workspace": w, "archived": false}),
        "TODAY" => json!({"workspace": w, "tz": tz?}),
        _ => json!({"workspace": w}),
    };
    out.as_object_mut()?.retain(|_, v| !v.is_null());
    Some(out)
}

/// GetLaunch: each part asked (`only`, else all) in its turn, after the events cursor. A boxed future of its own, as
/// it runs other calls of `CALLS`, its own list.
pub fn get_launch(call: Call, given: Value) -> crate::Answer {
    Box::pin(launch(call, given))
}

async fn launch(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetLaunchRequest = call.parse(given.clone())?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    for part in &req.only {
        match part.to_i32() {
            0 => found.push(("only".into(), "must not be in list [0]".into())),
            n if !(1..=19).contains(&n) => {
                found.push(("only".into(), "value must be one of the defined enum values".into()))
            }
            _ => {}
        }
    }
    match req.tz.as_ref().map(|tz| tz.chars().count()) {
        Some(0) => found.push(("tz".into(), "must be at least 1 characters".into())),
        Some(65..) => found.push(("tz".into(), "must be at most 64 characters".into())),
        _ => {}
    }
    invalid(found)?;
    let all: Vec<usize> = match req.only.is_empty() {
        true => (1..=19).collect(),
        false => req.only.iter().map(|n| n.to_i32() as usize).collect(),
    };
    let mut asked = vec![];
    all.into_iter().for_each(|n| {
        if !asked.contains(&n) {
            asked.push(n)
        }
    });
    // a call the board signed (X-MB-As) can't send parts on to Python over HTTP: it's handed back before any part runs
    let here = |&n: &usize| {
        let (name, _, service, method) = PARTS[n - 1];
        name == "THEMES" || CALLS.iter().any(|(s, m, _)| *s == service && *m == method)
    };
    if call.headers.contains_key("x-mb-as") && !asked.iter().all(here) {
        return Err(ApiError::to_python("a launch's parts only Python's core answers"));
    }
    let w = call.workspace(&req.workspace).await?;
    let cursor: i64 = call.db.query_one("SELECT last FROM events_head", &[]).await?.get(0);
    // each part on a connection of its own, this one back in the pool first: never two held at once
    let Call { db, p, core, w: checked, waiting, themes, wrote, headers, address } = call;
    let spent = db.spent.clone();
    drop(db);
    let (mut out, mut failed, mut to_python) = (Map::new(), HashMap::new(), vec![]);
    for &n in &asked {
        let (name, field, service, method) = PARTS[n - 1];
        let who = &CALLERS[&format!("{service}.{method}")];
        let number = |c: &String| ["people", "agents", "nodes"].iter().position(|k| k == c).map(|i| i as i32 + 1);
        if !who.iter().any(|c| number(c) == Some(p.caller())) {
            failed.insert(n, format!("{method} is for {}", who.join(" and ")));
            continue;
        }
        let got = if name == "THEMES" {
            // as launch.py: the version alone, so an app fetches them once it moved
            let sql = "SELECT version FROM person_themes WHERE member_id = $1";
            match core.pool.get().await {
                Ok(c) => Timed { c, spent: spent.clone() }
                    .query_opt(sql, &[&p.member_id])
                    .await
                    .map(|r| r.map_or(0, |r| r.get::<_, i64>(0)).into())
                    .map_err(ApiError::from),
                Err(e) => Err(e.into()),
            }
        } else {
            let Some(sub) = request(n, &given) else { continue };
            let Some((.., handler)) = CALLS.iter().find(|(s, m, _)| *s == service && *m == method) else {
                to_python.push(n);
                continue;
            };
            match core.pool.get().await {
                Ok(c) => {
                    let (p, core, w, themes, wrote) =
                        (p.clone(), core.clone(), checked.clone(), themes.clone(), wrote.clone());
                    let (headers, address, waiting) = (headers.clone(), address.clone(), waiting.clone());
                    let db = Timed { c, spent: spent.clone() };
                    handler(Call { db, p, core, w, waiting, themes, wrote, headers, address }, sub).await
                }
                Err(e) => Err(e.into()),
            }
        };
        match got {
            Ok(v) => drop(out.insert(field.into(), v)),
            Err(e) if e.code == "to_python" => {
                eprintln!("to python: GetLaunch {name}: {}", e.message);
                to_python.push(n);
            }
            Err(e) => drop(failed.insert(n, e.message)),
        }
    }
    if !to_python.is_empty() {
        if headers.contains_key("x-mb-as") {
            return Err(ApiError::to_python("a launch's parts only Python's core answers"));
        }
        // ONE GetLaunch for just these, as it came otherwise (its token, since and tz)
        let mut query: Vec<String> = to_python.iter().map(|n| format!("only=PART_{}", PARTS[n - 1].0)).collect();
        for k in ["since", "tz"] {
            if let Some(v) = given.get(k).and_then(Value::as_str) {
                query.push(format!("{k}={}", quote(v)));
            }
        }
        let uri = format!("/v1/workspaces/ws_{}/launch?{}", w.id, query.join("&"));
        let uri = uri.parse().map_err(|_| ApiError::new(500, "internal", "a launch's query isn't a URI"))?;
        let r = python::pass(
            &core.python,
            &Method::GET,
            &uri,
            &headers,
            &address,
            Default::default(),
            tokio::time::Instant::now(),
        )
        .await;
        let status = r.status();
        let body = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap_or_default();
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        match &body["launch"] {
            Value::Object(got) if status.is_success() => {
                for &n in &to_python {
                    if let Some(v) = got.get(PARTS[n - 1].1) {
                        out.insert(PARTS[n - 1].1.into(), v.clone());
                    }
                }
                for e in got.get("errors").and_then(Value::as_array).into_iter().flatten() {
                    let part = e["part"].as_str().and_then(|s| PARTS.iter().position(|p| format!("PART_{}", p.0) == s));
                    if let Some(i) = part {
                        failed.insert(i + 1, e["message"].as_str().unwrap_or_default().to_string());
                    }
                }
            }
            _ => {
                let why =
                    body["error"]["message"].as_str().map_or(format!("couldn't be read ({status})"), String::from);
                to_python.iter().for_each(|n| drop(failed.insert(*n, why.clone())));
            }
        }
    }
    out.insert("cursor".into(), json!({"id": format!("evt_{cursor}")}));
    let errors: Vec<Value> = asked
        .iter()
        .filter_map(|n| failed.remove(n).map(|m| json!({"part": format!("PART_{}", PARTS[n - 1].0), "message": m})))
        .collect();
    if !errors.is_empty() {
        out.insert("errors".into(), errors.into());
    }
    // as Call::answer writes it (the call's own was handed back above)
    let typed: pointman_types::pb::GetLaunchResponse = serde_json::from_value(json!({"launch": out})).map_err(|e| {
        eprintln!("answer: {e}");
        ApiError::new(500, "internal", "core built an answer its own types refuse")
    })?;
    Ok(crate::ints(serde_json::to_value(typed).unwrap_or(Value::Null)))
}
