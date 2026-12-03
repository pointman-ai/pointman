//! PaneLayoutService's GetPaneLayout (panes_service.proto) as Python's core answers it: typed/panes.py
//! `GetPaneLayout` over v1/panes.py `get_layout` and panes.py `layout_of`: the layout this device uses in the workspace,
//! its own unless it shares, the shared one for a token that isn't a device. The person's layout from before panes went
//! per device (`unclaimed`) becomes the first device's to read it.

use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::workspace::{invalid, rules};
use crate::{stamp, Call};

/// A layout's row, with who saved it last: `l` is `layouts`, or the rows an UPDATE returned.
const LAYOUT: &str = "SELECT l.version, l.layout, l.updated_at, e.id, l.device_id, l.unclaimed FROM {l} \
     LEFT JOIN members e ON e.id = l.updated_by";

/// panes.py `layout_of`: the row this device uses (`key`: its own id, 0 for the shared one), or the person's unclaimed
/// one, and whether reading it should claim it.
async fn layout_of(
    call: &Call,
    ws: i64,
    device: bool,
    key: i64,
) -> Result<(Option<tokio_postgres::Row>, bool), ApiError> {
    let sql = LAYOUT.replace("{l}", "layouts l")
        + " WHERE l.member_id = $1 AND l.workspace_id = $2 \
         AND (COALESCE(l.device_id, 0) = $3 OR (l.device_id IS NULL AND l.unclaimed))";
    let rows = call.db.query(&sql, &[&call.p.member_id, &ws, &key]).await?;
    let row = rows.iter().position(|r| r.get::<_, Option<i64>>(4).unwrap_or(0) == key);
    let before = rows.iter().position(|r| r.get::<_, Option<i64>>(4).is_none() && r.get::<_, bool>(5));
    let mut rows = rows.into_iter().map(Some).collect::<Vec<_>>();
    match (before, row) {
        (Some(b), None) if device => Ok((rows[b].take(), true)),
        (Some(b), Some(r)) if device && b == r => Ok((rows[b].take(), true)),
        (_, Some(r)) => Ok((rows[r].take(), false)),
        _ => Ok((None, false)),
    }
}

/// typed/panes.py `node_pb`: a tree of splits and panes.
fn node(n: &Value) -> Value {
    let Some(split) = n.get("split") else { return json!({"pane": n.get("pane").cloned().unwrap_or(json!({}))}) };
    let children: Vec<Value> = n.get("children").and_then(Value::as_array).into_iter().flatten().map(node).collect();
    let mut s = json!({"axis": if split == "h" { "AXIS_H" } else { "AXIS_V" }, "children": children});
    if let Some(r) = n.get("ratio").filter(|r| !r.is_null()) {
        s["ratio"] = r.clone();
    }
    json!({"split": s})
}

/// typed/panes.py `windows_pb`: a window's tabs, each its title and tree.
fn window(w: &Value) -> Value {
    let tab = |t: &Value| {
        let mut tab = json!({"root": node(&t["root"])});
        if let Some(title) = t.get("title").filter(|t| !t.is_null()) {
            tab["title"] = title.clone();
        }
        tab
    };
    let tabs: Vec<Value> = w["tabs"].as_array().into_iter().flatten().map(tab).collect();
    json!({"tab": w.get("tab").filter(|t| !t.is_null()).cloned().unwrap_or(json!(0)), "tabs": tabs})
}

/// GetPaneLayout: this device's layout in this workspace.
pub async fn get_pane_layout(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetPaneLayoutRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    // panes.py `device_of`: the device the token is, if an app registered its key
    let sql =
        "SELECT id, name, share_panes FROM devices WHERE member_id = $1 AND token_id = $2 ORDER BY id DESC LIMIT 1";
    let device = call.db.query_opt(sql, &[&call.p.member_id, &call.p.token_id]).await?;
    let key = device.as_ref().filter(|d| !d.get::<_, bool>(2)).map_or(0, |d| d.get::<_, i64>(0));
    let (mut row, claim) = layout_of(&call, w.id, device.is_some(), key).await?;
    if claim {
        let (me, ws) = (call.p.member_id, w.id);
        let tx = call.write().await?;
        let sql = "WITH l AS (UPDATE layouts SET device_id = $3, unclaimed = false WHERE member_id = $1 \
             AND workspace_id = $2 AND device_id IS NULL AND unclaimed RETURNING *) "
            .to_string()
            + &LAYOUT.replace("{l}", "l");
        let claimed = tx.query(&sql, &[&me, &ws, &(key != 0).then_some(key)]).await?.into_iter().next();
        tx.commit().await?;
        row = match claimed {
            Some(r) => Some(r),
            None => layout_of(&call, w.id, true, key).await?.0,
        };
    }
    let mut layout = json!({"version": 0});
    if let Some(r) = &row {
        let saved: Value = serde_json::from_str(&r.get::<_, String>(1)).unwrap_or(Value::Null);
        let windows: Vec<Value> =
            saved.get("windows").and_then(Value::as_array).into_iter().flatten().map(window).collect();
        layout = json!({"version": r.get::<_, i64>(0), "windows": windows});
        layout["updatedAt"] = stamp(r.get(2)).into();
        if let Some(by) = r.get::<_, Option<i64>>(3) {
            layout["updatedBy"] = json!({"id": format!("mem_{by}")});
        }
    }
    if let Some(d) = &device {
        layout["device"] = json!({"id": format!("dev_{}", d.get::<_, i64>(0)), "name": d.get::<_, String>(1),
                                  "shares": d.get::<_, bool>(2)});
    }
    let cards = linked(&call, &w, &[(&layout, "pointman.v1.PaneLayout")]).await?;
    call.answer::<pointman_types::pb::GetPaneLayoutResponse>(json!({"layout": layout, "linked": cards}))
}
