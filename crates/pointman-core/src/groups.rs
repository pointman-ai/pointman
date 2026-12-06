//! GroupService (conversations_service.proto) as Python's core answers it: typed/conversations.py over
//! server/v1/conversations.py's groups. A group is a person's own order of channels in a workspace, seen by nobody
//! else; an agent has none. Not audited, as Python's aren't.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::linked::linked;
use crate::workspace::{decode, invalid, not_found, pattern, rules, Workspace};
use crate::Call;

/// projects.py DIGITS: a rank's places.
const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// projects.py `between`: a rank strictly between `a` and `b` (None: an open end) that never ends in "0". None where
/// Python raises (ranks out of order, a place that isn't a digit).
pub(crate) fn between(a: Option<&str>, b: Option<&str>) -> Option<String> {
    let a = a.unwrap_or("").as_bytes();
    if b.is_some_and(|b| a >= b.as_bytes()) {
        return None;
    }
    let place = |s: &[u8], i: usize| if i < s.len() { DIGITS.iter().position(|&d| d == s[i]) } else { Some(0) };
    let (mut out, mut i, mut upper) = (vec![], 0, b.map(str::as_bytes));
    loop {
        let da = place(a, i)?;
        let db = match upper {
            None => DIGITS.len(),
            Some(u) => place(u, i)?,
        };
        if da == db {
            out.push(DIGITS[da]);
            i += 1;
            continue;
        }
        let m = (da + db) / 2;
        if m > da {
            out.push(DIGITS[m]);
            return Some(String::from_utf8(out).unwrap_or_default());
        }
        out.push(DIGITS[da]); // next to each other here: stay level with a and go a place further
        i += 1;
        upper = None;
    }
}

/// Python's `" ".join(name.split())`: runs of whitespace (str.isspace, which counts \x1c-\x1f too) as one space.
pub(crate) fn squeeze(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// conversations.py `person`: groups are a person's.
pub(crate) fn person(call: &Call) -> Result<(), ApiError> {
    if call.p.kind != "human" {
        return Err(ApiError::forbidden("groups are people's own: an agent has none"));
    }
    Ok(())
}

/// refs.proto's GroupRef rules at `at`: given (when `required`), its id of its shape.
pub(crate) fn group_rules(found: &mut Vec<(String, String)>, at: &str, r: Option<&pointman_types::pb::GroupRef>) {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^grp_[1-9][0-9]*$").unwrap());
    match r {
        None => found.push((at.into(), "value is required".into())),
        Some(r) => pattern(found, &format!("{at}.id"), &r.id, &ID),
    }
}

/// A name's length rules (min_len 1, max_len 200), as protovalidate words them.
pub(crate) fn name_rules(found: &mut Vec<(String, String)>, name: &str) {
    match name.chars().count() {
        0 => found.push(("name".into(), "must be at least 1 characters".into())),
        201.. => found.push(("name".into(), "must be at most 200 characters".into())),
        _ => {}
    }
}

/// models.py NewGroup's and GroupChanges' `name` (max_length 80), as pydantic words it (v1bits.py `checked`).
fn name_fits(name: &str) -> Result<(), ApiError> {
    if name.chars().count() > 80 {
        return Err(ApiError::new(422, "invalid_request", "name: String should have at most 80 characters"));
    }
    Ok(())
}

/// conversations.py `groups_out`: the person's groups in the workspace (or only the one numbered `only`), in their
/// order, each with its channels in order.
pub(crate) async fn groups_out(call: &Call, w: &Workspace, only: Option<i64>) -> Result<Vec<Value>, ApiError> {
    let rows = call
        .db
        .query(
            "SELECT g.id, g.name, g.folded, gc.channel_id FROM groups g \
             LEFT JOIN group_channels gc ON gc.group_id = g.id \
             WHERE g.member_id = $1 AND g.workspace_id = $2 AND ($3::bigint IS NULL OR g.id = $3) \
             ORDER BY g.rank, gc.rank",
            &[&call.p.member_id, &w.id, &only],
        )
        .await?;
    let mut out: Vec<(i64, Value)> = vec![];
    for r in rows {
        let (id, name, folded, channel): (i64, String, bool, Option<i64>) = (r.get(0), r.get(1), r.get(2), r.get(3));
        if out.last().is_none_or(|(at, _)| *at != id) {
            out.push((id, json!({"id": format!("grp_{id}"), "name": name, "folded": folded, "channels": []})));
        }
        if let (Some(ch), Some((_, g))) = (channel, out.last_mut()) {
            g["channels"].as_array_mut().unwrap().push(json!({"id": format!("ch_{ch}")}));
        }
    }
    Ok(out.into_iter().map(|(_, g)| g).collect())
}

/// conversations.py `group_row`: one of the person's groups in the workspace, by its id, as its number and rank.
async fn group_row(
    db: &crate::Timed<impl deadpool_postgres::GenericClient>,
    call: &Call,
    w: &Workspace,
    id: &str,
) -> Result<(i64, String), ApiError> {
    let n = decode("grp", "group", id)?;
    let row = db
        .query_opt(
            "SELECT id, rank FROM groups WHERE id = $1 AND member_id = $2 AND workspace_id = $3",
            &[&n, &call.p.member_id, &w.id],
        )
        .await?
        .ok_or_else(|| not_found("group"))?;
    Ok((row.get(0), row.get(1)))
}

/// One group and the cards of its channels.
async fn one(call: &Call, w: &Workspace, id: i64) -> Result<Value, ApiError> {
    let g = groups_out(call, w, Some(id)).await?.remove(0);
    let cards = linked(call, w, &[(&g, "pointman.v1.Group")]).await?;
    Ok(json!({"group": g, "linked": cards}))
}

pub(crate) fn out_of_order() -> ApiError {
    ApiError::new(500, "internal", "ranks out of order")
}

/// ListGroups: your groups, in your order.
pub async fn list_groups(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListGroupsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    person(&call)?;
    let groups = groups_out(&call, &w, None).await?;
    let held: Vec<(&Value, &str)> = groups.iter().map(|g| (g, "pointman.v1.Group")).collect();
    let cards = linked(&call, &w, &held).await?;
    call.answer::<pointman_types::pb::ListGroupsResponse>(json!({"groups": groups, "linked": cards}))
}

/// CreateGroup: a new group of yours, last.
pub async fn create_group(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreateGroupRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    name_rules(&mut found, &req.name);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    name_fits(&req.name)?;
    person(&call)?;
    let me = call.p.member_id;
    let tx = call.write().await?;
    let last: Option<String> = tx
        .query_one("SELECT MAX(rank) FROM groups WHERE member_id = $1 AND workspace_id = $2", &[&me, &w.id])
        .await?
        .get(0);
    let rank = between(last.as_deref(), None).ok_or_else(out_of_order)?;
    let id: i64 = tx
        .query_one(
            "INSERT INTO groups (workspace_id, member_id, name, rank) VALUES ($1, $2, $3, $4) RETURNING id",
            &[&w.id, &me, &squeeze(&req.name), &rank],
        )
        .await?
        .get(0);
    tx.commit().await?;
    let out = one(&call, &w, id).await?;
    call.answer::<pointman_types::pb::CreateGroupResponse>(out)
}

/// UpdateGroup: only what update_mask names changes (name, folded, after); `after` named but not given puts it first.
pub async fn update_group(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("group").is_some();
    let req: pointman_types::pb::UpdateGroupRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    group_rules(&mut found, "group", set.then_some(&*req.group));
    if let Some(name) = &req.name {
        name_rules(&mut found, name);
    }
    if req.after.is_set() {
        group_rules(&mut found, "after", Some(&*req.after));
    }
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let mut paths: Vec<String> = req.update_mask.as_option().map(|m| m.paths.clone()).unwrap_or_default();
    if paths.is_empty() {
        let given = [("name", req.name.is_some()), ("folded", req.folded.is_some()), ("after", req.after.is_set())];
        paths = given.iter().filter(|(_, g)| *g).map(|(k, _)| k.to_string()).collect();
    }
    if paths.iter().any(|p| !["name", "folded", "after"].contains(&p.as_str())) {
        return Err(ApiError::new(422, "invalid_request", "update_mask: name, folded, after"));
    }
    let named = |k: &str| paths.iter().any(|p| p == k);
    // GroupChanges: a name named in the mask but not given is "" (min_length 1)
    let name = named("name").then(|| req.name.clone().unwrap_or_default());
    if let Some(name) = &name {
        if name.is_empty() {
            return Err(ApiError::new(422, "invalid_request", "name: String should have at least 1 character"));
        }
        name_fits(name)?;
    }
    let folded = named("folded").then(|| req.folded.unwrap_or(false));
    let after = named("after").then(|| if req.after.is_set() { req.after.id.clone() } else { String::new() });
    person(&call)?;
    let (row, _) = group_row(&call.db, &call, &w, &req.group.id).await?;
    let me = call.p.member_id;
    let after_rank = match after.as_deref() {
        Some(a) if !a.is_empty() => Some(group_row(&call.db, &call, &w, a).await?.1),
        _ => None,
    };
    let tx = call.write().await?;
    if let Some(name) = &name {
        tx.execute("UPDATE groups SET name = $1 WHERE id = $2", &[&squeeze(name), &row]).await?;
    }
    if let Some(folded) = folded {
        tx.execute("UPDATE groups SET folded = $1 WHERE id = $2", &[&folded, &row]).await?;
    }
    if after.is_some() {
        // conversations.py `rank_after`: just after `after_rank` (None: first) among the person's other groups
        let next: Option<String> = tx
            .query_one(
                "SELECT MIN(rank) FROM groups WHERE member_id = $1 AND workspace_id = $2 AND id <> $3 \
                 AND ($4::text IS NULL OR rank > $4)",
                &[&me, &w.id, &row, &after_rank],
            )
            .await?
            .get(0);
        let rank = between(after_rank.as_deref(), next.as_deref()).ok_or_else(out_of_order)?;
        tx.execute("UPDATE groups SET rank = $1 WHERE id = $2", &[&rank, &row]).await?;
    }
    tx.commit().await?;
    let out = one(&call, &w, row).await?;
    call.answer::<pointman_types::pb::UpdateGroupResponse>(out)
}

/// DeleteGroup: its channels are left ungrouped.
pub async fn delete_group(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = given.get("group").is_some();
    let req: pointman_types::pb::DeleteGroupRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    group_rules(&mut found, "group", set.then_some(&*req.group));
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    person(&call)?;
    let (row, _) = group_row(&call.db, &call, &w, &req.group.id).await?;
    let tx = call.write().await?;
    tx.execute("DELETE FROM groups WHERE id = $1", &[&row]).await?;
    tx.commit().await?;
    call.answer::<pointman_types::pb::DeleteGroupResponse>(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_as_projects_py_does() {
        // projects.between, from Python
        assert_eq!(between(None, None).unwrap(), "i");
        assert_eq!(between(Some("i"), None).unwrap(), "r");
        assert_eq!(between(None, Some("i")).unwrap(), "9");
        assert_eq!(between(Some("i"), Some("j")).unwrap(), "ii");
        assert_eq!(between(Some("z"), None).unwrap(), "zi");
        assert!(between(Some("j"), Some("i")).is_none());
    }

    #[test]
    fn squeezes_whitespace_as_python_splits_it() {
        assert_eq!(squeeze("  Eng \t\n ops\x1fx "), "Eng ops x");
        assert_eq!(squeeze("a\u{a0}b"), "a b");
    }
}
