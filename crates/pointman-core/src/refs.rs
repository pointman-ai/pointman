//! Every named reference in an answer with both halves (typed/refs.py `fill`): a Ref of refs.proto that has a `name`
//! gets its name when the call gave only its id, and its id when it gave only its name, one query per kind, so a reader
//! never makes a second call to show a name. What isn't there is left as it is.

use std::collections::{HashMap, HashSet};

use buffa_descriptor::{FieldKind, MessageIndex, SingularKind};
use serde_json::{Map, Value};

use crate::auth::Principal;
use crate::config::slug;
use crate::error::ApiError;
use crate::workspace::{member_seen, Workspace};

/// A device as its person's settings and pane addresses know it: its short name (two alike: `ipad-2`).
pub struct Device {
    pub id: i64,
    pub name: String,
    pub kind: Option<String>,
    pub token_id: Option<i64>,
}

/// The person's devices, oldest first (pane_agents.devices_of). Neither an old key a newer one replaced nor a
/// machine's own key is one.
pub async fn devices_of(db: &crate::Db, member_id: i64) -> Result<Vec<Device>, ApiError> {
    let rows = db
        .query(
            "SELECT id, name, token_id, kind FROM devices WHERE member_id = $1 AND replaced_by IS NULL \
             AND kind <> 'machine' ORDER BY id",
            &[&member_id],
        )
        .await?;
    let mut seen = HashMap::new();
    Ok(rows
        .iter()
        .map(|r| {
            let base = slug(r.get(1));
            let n = seen.entry(base.clone()).and_modify(|n| *n += 1).or_insert(1);
            let name = if *n == 1 { base } else { format!("{base}-{n}") };
            Device { id: r.get(0), name, token_id: r.get(2), kind: r.get(3) }
        })
        .collect())
}

/// A named Ref's kind (TaskRef: task, FileVersionRef: file_version), or None for a message that isn't one.
fn kind_of(m: MessageIndex) -> Option<String> {
    let pool = pointman_types::pool();
    let d = pool.message(m);
    let short = d.full_name().strip_prefix("pointman.v1.")?.strip_suffix("Ref")?;
    let in_refs = pool.file_containing_symbol(d.full_name())?.name.as_deref() == Some("pointman/v1/refs.proto");
    (in_refs && short != "Object" && d.fields().iter().any(|f| f.name() == "name"))
        .then(|| pointman_client::doors::snake(short))
}

/// Calls `found` with each named Ref inside `v` (a message of type `m`, as JSON), in order.
fn walk(v: &mut Value, m: MessageIndex, found: &mut dyn FnMut(&str, &mut Map<String, Value>)) {
    let Value::Object(o) = v else { return };
    if let Some(kind) = kind_of(m) {
        return found(&kind, o);
    }
    for f in pointman_types::pool().message(m).fields() {
        let Some(held) = o.get_mut(f.json_name()) else { continue };
        match f.kind() {
            FieldKind::Singular(SingularKind::Message(sub)) => walk(held, sub, found),
            FieldKind::List(SingularKind::Message(sub)) => {
                held.as_array_mut().into_iter().flatten().for_each(|item| walk(item, sub, found))
            }
            FieldKind::Map { value: SingularKind::Message(sub), .. } => {
                held.as_object_mut().into_iter().flat_map(|o| o.values_mut()).for_each(|item| walk(item, sub, found))
            }
            _ => {}
        }
    }
}

fn number(id: &str) -> Option<i64> {
    id.rsplit_once('_').and_then(|(_, n)| n.parse().ok()).filter(|n| *n > 0)
}

/// `out`, a message of type `message` as JSON, with every named Ref's both halves.
///
/// `w`: the call's workspace, where a member is named only to a reader who may see them named (refs.py _read_names,
/// workspace.rs `member_seen`). `in_workspace`: the call has one, so a call that never checked it names no member.
pub async fn fill(
    db: &crate::Db,
    p: &Principal,
    out: &mut Value,
    message: &str,
    in_workspace: bool,
    w: Option<&Workspace>,
) -> Result<(), ApiError> {
    let Some(m) = pointman_types::pool().message_index(message) else { return Ok(()) };
    let (mut want_names, mut want_ids) =
        (HashMap::<String, HashSet<i64>>::new(), HashMap::<String, HashSet<String>>::new());
    walk(out, m, &mut |kind, r| match (r.get("id").and_then(Value::as_str), r.get("name").and_then(Value::as_str)) {
        (Some(id), None) => want_names.entry(kind.into()).or_default().extend(number(id)),
        (None, Some(name)) => {
            want_ids.entry(kind.into()).or_default().insert(name.into());
        }
        _ => {}
    });
    if in_workspace && w.is_none() && (want_names.contains_key("member") || want_ids.contains_key("member")) {
        return Err(ApiError::new(500, "internal", "a workspace's call named a member before checking its workspace"));
    }
    let mut names_of: HashMap<String, HashMap<i64, String>> = HashMap::new();
    for (kind, numbers) in want_names {
        let numbers: Vec<i64> = numbers.into_iter().collect();
        let found = match kind.as_str() {
            // a call outside a workspace names every member (refs.py _read_names); a workspace's call only those its
            // reader may see
            "member" => match w {
                None => db.query("SELECT id, handle FROM members WHERE id = ANY($1)", &[&numbers]).await?,
                Some(w) => {
                    let may = member_seen("$2", "$3");
                    let sql = format!("SELECT m.id, m.handle FROM members m WHERE m.id = ANY($1) AND {may}");
                    db.query(&sql, &[&numbers, &w.id, &p.member_id]).await?
                }
            }
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect(),
            "machine" => db
                .query("SELECT id, name FROM machines WHERE id = ANY($1)", &[&numbers])
                .await?
                .iter()
                .map(|r| (r.get(0), r.get(1)))
                .collect(),
            // an item by its ref (an initiative by its slug), named only in the call's workspace (refs.py _read_names)
            "item" | "initiative" | "project" | "epic" | "task" => db
                .query(
                    "SELECT id, CASE WHEN level = 'initiative' THEN slug ELSE ref END FROM items \
                     WHERE id = ANY($1) AND ($2::bigint IS NULL OR workspace_id = $2)",
                    &[&numbers, &w.map(|w| w.id)],
                )
                .await?
                .iter()
                .filter_map(|r| r.get::<_, Option<String>>(1).filter(|n| !n.is_empty()).map(|n| (r.get(0), n)))
                .collect(),
            // a workflow by its name, only in the call's workspace (refs.py _names)
            "workflow" => db
                .query(
                    "SELECT id, name FROM workflows WHERE id = ANY($1) AND ($2::bigint IS NULL OR workspace_id = $2)",
                    &[&numbers, &w.map(|w| w.id)],
                )
                .await?
                .iter()
                .map(|r| (r.get(0), r.get(1)))
                .collect(),
            // a vault item of the call's workspace (names.py secret_names); none without one
            "secret" => match w {
                Some(w) => db
                    .query(
                        "SELECT id, name FROM vault_items WHERE id = ANY($1) AND workspace_id = $2",
                        &[&numbers, &w.id],
                    )
                    .await?
                    .iter()
                    .map(|r| (r.get(0), r.get(1)))
                    .collect(),
                None => HashMap::new(),
            },
            // only the call's own workspace, by its slug (refs.py _names)
            "workspace" => w.filter(|w| numbers.contains(&w.id)).map(|w| (w.id, w.slug.clone())).into_iter().collect(),
            "device" => {
                let owners = db.query("SELECT DISTINCT member_id FROM devices WHERE id = ANY($1)", &[&numbers]).await?;
                let mut out = HashMap::new();
                for owner in owners {
                    for d in devices_of(db, owner.get(0)).await? {
                        if numbers.contains(&d.id) {
                            out.insert(d.id, d.name);
                        }
                    }
                }
                out
            }
            _ => HashMap::new(),
        };
        names_of.insert(kind, found);
    }
    let mut ids_of: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (kind, names) in want_ids {
        let found = match kind.as_str() {
            "member" => {
                let handles: Vec<String> = names.iter().map(|n| n.trim_start_matches('@').to_lowercase()).collect();
                let rows = db.query("SELECT id, handle FROM members WHERE handle = ANY($1)", &[&handles]).await?;
                let by: HashMap<String, i64> = rows.iter().map(|r| (r.get(1), r.get(0))).collect();
                names
                    .iter()
                    .filter_map(|n| {
                        by.get(&n.trim_start_matches('@').to_lowercase()).map(|id| (n.clone(), format!("mem_{id}")))
                    })
                    .collect()
            }
            // a machine by its name exactly (names.py found_ids)
            "machine" => {
                let given: Vec<&String> = names.iter().collect();
                db.query("SELECT id, name FROM machines WHERE name = ANY($1)", &[&given])
                    .await?
                    .iter()
                    .map(|r| (r.get::<_, String>(1), format!("machine_{}", r.get::<_, i64>(0))))
                    .collect()
            }
            // a vault item by its name exactly, in the call's workspace when there's one (names.py found_ids)
            "secret" => {
                let given: Vec<&String> = names.iter().collect();
                db.query(
                    "SELECT id, name FROM vault_items WHERE name = ANY($1) AND ($2::bigint IS NULL OR workspace_id = $2)",
                    &[&given, &w.map(|w| w.id)],
                )
                .await?
                .iter()
                .map(|r| (r.get::<_, String>(1), format!("secret_{}", r.get::<_, i64>(0))))
                .collect()
            }
            // a device's name is its short name among the caller's own devices: a person's (refs.py _ids)
            "device" if p.kind == "human" => devices_of(db, p.member_id)
                .await?
                .into_iter()
                .filter(|d| names.contains(&d.name))
                .map(|d| (d.name, format!("dev_{}", d.id)))
                .collect(),
            _ => HashMap::new(),
        };
        ids_of.insert(kind, found);
    }
    walk(out, m, &mut |kind, r| match (r.get("id").and_then(Value::as_str), r.get("name").and_then(Value::as_str)) {
        (Some(id), None) => {
            if let Some(name) = number(id).and_then(|n| names_of.get(kind)?.get(&n)) {
                r.insert("name".into(), name.clone().into());
            }
        }
        (None, Some(name)) => {
            if let Some(id) = ids_of.get(kind).and_then(|f| f.get(name)) {
                r.insert("id".into(), id.clone().into());
            }
        }
        _ => {}
    });
    Ok(())
}
