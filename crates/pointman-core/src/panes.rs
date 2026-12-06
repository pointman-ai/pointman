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

/// One page of Python's typed/v1bits.py `paged` over panes in id order: those after `after` (`int()` of what follows its
/// last `_`), at most `limit` (50 unless given, 1 to 200), and the next page's `after` when there's more.
fn paged(
    rows: Vec<tokio_postgres::Row>,
    p: &pointman_types::pb::PageRequest,
) -> Result<(Vec<tokio_postgres::Row>, Option<String>), ApiError> {
    let limit = p.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: from 1 to 200"));
    }
    let after = match p.after.as_deref() {
        None => None,
        Some(a) => Some(after_number(a)?),
    };
    let mut rows: Vec<_> =
        rows.into_iter().filter(|r| after.is_none_or(|n| i128::from(r.get::<_, i64>(0)) > n)).collect();
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = more.then(|| format!("pane_{}", rows.last().map_or(0, |r| r.get::<_, i64>(0))));
    Ok((rows, next))
}

/// Python's `int(after.rsplit("_", 1)[1])`: its whitespace stripped, a sign, then digits (no `_` can follow the last
/// one). Anything past ASCII goes to Python, whose int() takes other digits and spaces.
fn after_number(after: &str) -> Result<i128, ApiError> {
    let bad = || ApiError::new(422, "invalid_request", "page.after: the `next` of the last page");
    let (_, tail) = after.rsplit_once('_').ok_or_else(bad)?;
    if !tail.is_ascii() {
        return Err(ApiError::to_python("a page's `after` past ASCII"));
    }
    let n = tail.trim_matches(|c: char| matches!(c, ' ' | '\t'..='\r' | '\x1c'..='\x1f'));
    let (neg, digits) = match n.as_bytes().first() {
        Some(b'-') => (true, &n[1..]),
        Some(b'+') => (false, &n[1..]),
        _ => (false, n),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    // past any pane's id either way: only its sign matters then
    let v = digits.trim_start_matches('0').parse::<i128>().unwrap_or(if digits.trim_start_matches('0').is_empty() {
        0
    } else {
        i128::MAX
    });
    Ok(if neg { -v } else { v })
}

/// typed/panes.py `pane_pb` of v1/panes.py `pane_out` for an open pane: its state, format and title as the relay holds
/// them (pane_live.py's newest copy), else as its row has them, opening.
fn pane_out(r: &tokio_postgres::Row) -> Value {
    let id: i64 = r.get(0);
    let away: Option<bool> = r.get(8);
    let some = |i: usize| r.get::<_, Option<String>>(i).filter(|s| !s.is_empty());
    let live_format = some(9);
    let state = match (away, &live_format) {
        (Some(true), _) => "STATE_AWAY",
        (Some(false), Some(_)) => "STATE_OPEN",
        _ => "STATE_OPENING",
    };
    let mut out = json!({"id": format!("pane_{id}"), "state": state, "openedAt": stamp(r.get(6))});
    let open: String = r.get(2);
    if !open.is_empty() {
        out["open"] = open.into();
    }
    if let Some(e) = some(1) {
        out["extension"] = json!({"id": e});
    }
    if let Some(m) = some(3) {
        out["machine"] = json!({"name": m});
    }
    // typed/v1bits.py `value`: a word PaneFormat hasn't is none
    let format =
        live_format.or_else(|| some(4)).map(|f| format!("PANE_FORMAT_{}", f.to_uppercase().replace(['-', '.'], "_")));
    if let Some(f) =
        format.filter(|f| ["BLOCKS", "BOARD", "PAGE", "VIDEO", "CALL"].iter().any(|k| f == &format!("PANE_FORMAT_{k}")))
    {
        out["format"] = f.into();
    }
    if let Some(t) = some(10).or_else(|| r.get::<_, Option<String>>(5)) {
        out["title"] = t.into();
    }
    if let Some(why) = r.get::<_, Option<String>>(7) {
        out["closeReason"] = why.into();
    }
    out
}

/// ListPanes: your panes open now, oldest first.
pub async fn list_panes(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListPanesRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let sql = "SELECT p.id, p.extension, p.pane, (SELECT name FROM machines WHERE id = p.machine_id), p.format, \
         p.title, p.opened_at, p.close_reason, l.away, l.format, l.title FROM panes p \
         LEFT JOIN LATERAL (SELECT away, format, title FROM pane_live WHERE pane_id = p.id ORDER BY at DESC LIMIT 1) l \
         ON true WHERE p.workspace_id = $1 AND p.member_id = $2 AND p.closed_at IS NULL ORDER BY p.id";
    let rows = call.db.query(sql, &[&w.id, &call.p.member_id]).await?;
    let (rows, next) = paged(rows, &req.page)?;
    let panes: Vec<Value> = rows.iter().map(pane_out).collect();
    let held: Vec<(&Value, &str)> = panes.iter().map(|p| (p, "pointman.v1.Pane")).collect();
    let mut out = json!({"panes": panes, "linked": linked(&call, &w, &held).await?});
    if let Some(next) = next {
        out["page"] = json!({"next": next});
    }
    call.answer::<pointman_types::pb::ListPanesResponse>(out)
}
