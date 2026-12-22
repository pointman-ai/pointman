//! A post's edits (typed/blockrows.py `change` and `save`, under typed/conversations.py UpdatePost and typed/posts.py's
//! BlockService): the post's rows read under Python's writer lock as protobuf JSON, changed (replaced whole, or one
//! block added, replaced, removed or moved), checked as a new post's are (post_display.rs), and saved as board.edit
//! saves them: its words, edited time, mentions, references and audit row, its files attached afresh and its rows
//! rewritten, a block given with its id keeping its row. Rust answers only a change it surely makes as Python does: a
//! node's, someone else's post, a post with a chart, an Ask or another drawn block, a block in tabs or custom, and
//! every refusal of the change itself go to Python (before the write, or handed over from under the lock).

use serde_json::{json, Value};

use crate::channels::post_row;
use crate::error::ApiError;
use crate::linked::linked;
use crate::post_display::{checked_json, images_here, Display, Row};
use crate::post_words::mentioned;
use crate::post_writes::writable;
use crate::posts::render;
use crate::text_refs::{python_only, store_refs};
use crate::today::py_space;
use crate::workspace::{decode, Workspace};
use crate::{now, py, Call, Tx};

/// blockrows.MAX_FILES.
const FILES_MAX: usize = 12;

/// One change to a post's blocks, as the call gives it.
enum Edit {
    Whole(Vec<Value>),
    Create { after: Option<String>, block: Value },
    Update(Value),
    Delete(String),
    Move { block: String, after: Option<String> },
}

/// A block's id in a tree of protobuf JSON.
fn id_of(b: &Value) -> Option<&str> {
    b.get("id").and_then(Value::as_str)
}

/// A stack's children (blockrows.dict_kids, for the one layout answered here).
fn kids(b: &mut Value) -> Option<&mut Vec<Value>> {
    b.get_mut("layout")?.get_mut("stack")?.get_mut("children")?.as_array_mut()
}

/// blockrows.find: the list a block is in, and its place there.
fn find<'a>(list: &'a mut Vec<Value>, id: &str) -> Option<(&'a mut Vec<Value>, usize)> {
    if let Some(i) = list.iter().position(|b| id_of(b) == Some(id)) {
        return Some((list, i));
    }
    for b in list.iter_mut() {
        if let Some(got) = kids(b).and_then(|k| find(k, id)) {
            return Some(got);
        }
    }
    None
}

/// The change made to the post's blocks (typed/posts.py's edits); None for what Python refuses (a block that isn't
/// there, a post's last block, a block put after itself or inside itself).
fn edited(mut tree: Vec<Value>, edit: Edit) -> Option<Vec<Value>> {
    match edit {
        Edit::Whole(blocks) => return Some(blocks),
        Edit::Create { after, block } => {
            let (list, at) = match &after {
                Some(a) => find(&mut tree, a)?,
                None => (&mut tree, usize::MAX),
            };
            list.insert(at.wrapping_add(1), block);
        }
        Edit::Update(mut new) => {
            let id = id_of(&new)?.to_string();
            let (list, at) = find(&mut tree, &id)?;
            // blockrows.kept_children: a stack sent with no children keeps the ones it has
            let none = |b: &mut Value| kids(b).is_none_or(|k| k.is_empty());
            if none(&mut new) && !none(&mut list[at]) {
                let old = std::mem::take(kids(&mut list[at])?);
                if let Some(s) = new.get_mut("layout").and_then(|l| l.get_mut("stack")).and_then(Value::as_object_mut) {
                    s.insert("children".into(), Value::Array(old));
                }
            }
            list[at] = new;
        }
        Edit::Delete(id) => {
            let (list, at) = find(&mut tree, &id)?;
            list.remove(at);
            if tree.is_empty() {
                return None;
            }
        }
        Edit::Move { block, after } => {
            let (list, at) = find(&mut tree, &block)?;
            let moving = list.remove(at);
            match after {
                Some(a) => {
                    if a == block || find(&mut vec![moving.clone()], &a).is_some() {
                        return None;
                    }
                    let (list, at) = find(&mut tree, &a)?;
                    list.insert(at + 1, moving);
                }
                None => list.insert(0, moving),
            }
        }
    }
    Some(tree)
}

/// Each block's row id, in the shape of its tree: None for a new block.
struct Ids {
    id: Option<i64>,
    kids: Vec<Ids>,
}

/// A tree's ids taken out (post_display checks blocks without them), each one a row of the post's, once; None for one
/// Python refuses, and for a block this file doesn't change (a chart, whose redraw isn't an edit, or an Ask).
fn strip(b: &mut Value, old: &[i64], seen: &mut Vec<i64>) -> Option<Ids> {
    if b.get("chart").is_some() || b.get("ask").is_some() {
        return None;
    }
    let id = match b.as_object_mut()?.shift_remove("id") {
        None => None,
        Some(v) => {
            let n = decode("block", "block", v.as_str()?).ok()?;
            if !old.contains(&n) || seen.contains(&n) {
                return None;
            }
            seen.push(n);
            Some(n)
        }
    };
    let kids = match kids(b) {
        Some(k) => k.iter_mut().map(|c| strip(c, old, seen)).collect::<Option<_>>()?,
        None => vec![],
    };
    Some(Ids { id, kids })
}

/// The post's blocks as its rows keep them, as protobuf JSON with their ids; None for rows this file doesn't change.
async fn current(tx: &Tx<'_>, mid: i64) -> Result<Option<(Vec<Value>, Vec<i64>)>, ApiError> {
    let sql = "SELECT id, parent_id, slot, family, body FROM post_blocks WHERE message_id = $1 ORDER BY position, id";
    let rows = tx.query(sql, &[&mid]).await?;
    let mut all = vec![];
    for r in &rows {
        let (slot, family): (String, String) = (r.get(2), r.get(3));
        if !slot.is_empty() || ["chart", "ask", "spawn", "extension_answer"].contains(&family.as_str()) {
            return Ok(None);
        }
        let Ok(mut body) = serde_json::from_str::<Value>(&r.get::<_, String>(4)) else { return Ok(None) };
        body.as_object_mut().map(|o| o.insert("id".into(), json!(format!("block_{}", r.get::<_, i64>(0)))));
        all.push((r.get::<_, i64>(0), r.get::<_, Option<i64>>(1), body));
    }
    fn under(all: &[(i64, Option<i64>, Value)], parent: Option<i64>) -> Option<Vec<Value>> {
        let mut out = vec![];
        for (id, _, body) in all.iter().filter(|(_, p, _)| *p == parent) {
            let mut b = body.clone();
            let children = under(all, Some(*id))?;
            if !children.is_empty() {
                let stack = b.get_mut("layout")?.get_mut("stack")?.as_object_mut()?;
                stack.insert("children".into(), Value::Array(children));
            }
            out.push(b);
        }
        Some(out)
    }
    let ids = all.iter().map(|(id, _, _)| *id).collect();
    Ok(under(&all, None).map(|tree| (tree, ids)))
}

/// blockrows.write: each row put back (a given id keeps its row), depth first in Python's order, then the rest gone.
async fn rewrite(tx: &Tx<'_>, mid: i64, rows: &[Row], ids: &[Ids]) -> Result<(), ApiError> {
    let mut todo: Vec<(&Row, &Ids, Option<i64>, i32)> =
        rows.iter().zip(ids).enumerate().rev().map(|(i, (r, n))| (r, n, None, i as i32)).collect();
    let mut kept = vec![];
    while let Some((row, ids, parent, position)) = todo.pop() {
        let n: i64 = match ids.id {
            Some(n) => {
                let sql = "UPDATE post_blocks SET parent_id = $1, slot = $2, position = $3, family = $4, body = $5 \
                           WHERE id = $6";
                tx.execute(sql, &[&parent, &row.slot, &position, &row.family, &row.body, &n]).await?;
                n
            }
            None => tx
                .query_one(
                    "INSERT INTO post_blocks (message_id, parent_id, slot, position, family, body) \
                     VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
                    &[&mid, &parent, &row.slot, &position, &row.family, &row.body],
                )
                .await?
                .get(0),
        };
        kept.push(n);
        let children = row.children.iter().zip(&ids.kids).enumerate().rev();
        todo.extend(children.map(|(i, (c, k))| (c, k, Some(n), i as i32)));
    }
    tx.execute("DELETE FROM post_blocks WHERE message_id = $1 AND NOT (id = ANY($2))", &[&mid, &kept]).await?;
    Ok(())
}

/// Rows and ids of the same shape: post_display makes a row per block, its children per child.
fn same_shape(rows: &[Row], ids: &[Ids]) -> bool {
    rows.len() == ids.len() && rows.iter().zip(ids).all(|(r, i)| same_shape(&r.children, &i.kids))
}

/// A post's blocks changed by `edit` and saved, in one write under the lock, then the post read back.
async fn change<T: serde::Serialize + serde::de::DeserializeOwned>(
    mut call: Call,
    workspace: &pointman_types::pb::WorkspaceRef,
    post: &str,
    edit: Edit,
    response: &str,
) -> Result<Value, ApiError> {
    if call.p.is_node() {
        return Err(ApiError::to_python("a node's edit"));
    }
    if decode("post", "post", post).is_err() || post[5..].starts_with('0') {
        return Err(ApiError::to_python("a request protovalidate refuses"));
    }
    let w: Workspace = call.workspace(workspace).await?;
    let (mid, channel, _) = post_row(&call, &w, post).await?;
    let me = call.p.member_id;
    let sql = "SELECT 1 FROM messages WHERE id = $1 AND author_id = $2";
    if call.db.query_opt(sql, &[&mid, &me]).await?.is_none() {
        return Err(ApiError::to_python("someone else's post (Python's 403)"));
    }

    let wrote = call.wrote.clone();
    let tx = call.write().await?;
    let sql = "SELECT m.body, c.workspace_id FROM messages m JOIN channels c ON c.id = m.channel_id \
               WHERE m.id = $1 AND m.author_id = $2 AND m.deleted = 0 AND m.channel_id = $3";
    let Some(m) = tx.query_opt(sql, &[&mid, &me, &channel]).await? else {
        return Err(tx.hand_over(&wrote, "a post deleted or moved since it was read").await);
    };
    let (was, ws): (String, i64) = (m.get(0), m.get(1));
    let Some((tree, old)) = current(&tx, mid).await? else {
        return Err(tx.hand_over(&wrote, "a post with a chart, a drawn block or tabs").await);
    };
    let Some(mut tree) = edited(tree, edit) else {
        return Err(tx.hand_over(&wrote, "a change Python refuses").await);
    };
    let mut seen = vec![];
    let Some(ids) = tree.iter_mut().map(|b| strip(b, &old, &mut seen)).collect::<Option<Vec<_>>>() else {
        return Err(tx.hand_over(&wrote, "a block id, a chart or an Ask Python checks").await);
    };
    let Some(Display { text, rows, files, images }) = checked_json(&tree).filter(|d| same_shape(&d.rows, &ids)) else {
        return Err(tx.hand_over(&wrote, "blocks Python checks or refuses").await);
    };
    if files.len() > FILES_MAX || python_only(&text).is_some() {
        return Err(tx.hand_over(&wrote, "files over a post's limit, or words only Python reads").await);
    }
    if !crate::post_create::files_seen(&tx, ws, me, &files).await? || !images_here(&tx, ws, &images).await? {
        return Err(tx.hand_over(&wrote, "a file the author may not attach or show (Python's 404 or 422)").await);
    }
    writable(&tx, channel).await?;

    // board.edit: its words, edited time, mentions and references, its audit row when the words changed
    let body = text.trim_matches(py_space);
    if body != was {
        tx.execute(
            "INSERT INTO audit (at, workspace_id, member_id, token_id, token_kind, action, target, detail) \
             VALUES ($1, $2, $3, NULL, NULL, 'post.edit', $4, $5)",
            &[&now(), &ws, &me, &format!("post_{mid}"), &py::dumps(&json!({"was": was}), true)],
        )
        .await?;
    }
    tx.execute("UPDATE messages SET body = $1, edited_at = $2 WHERE id = $3", &[&body, &now(), &mid]).await?;
    tx.execute("DELETE FROM mentions WHERE message_id = $1", &[&mid]).await?;
    for m in mentioned(&tx, ws, &text).await? {
        if m != me {
            let sql = "INSERT INTO mentions (message_id, member_id) VALUES ($1, $2) ON CONFLICT DO NOTHING";
            tx.execute(sql, &[&mid, &m]).await?;
        }
    }
    store_refs(&tx, ws, "post", mid, body).await?;
    // board.reattach, then blockrows.write
    tx.execute("DELETE FROM message_attachments WHERE message_id = $1", &[&mid]).await?;
    for (i, (asset, version)) in files.iter().enumerate() {
        tx.execute(
            "INSERT INTO message_attachments (message_id, position, asset_id, version_id) VALUES ($1, $2, $3, $4)",
            &[&mid, &(i as i64), asset, version],
        )
        .await?;
    }
    rewrite(&tx, mid, &rows, &ids).await?;
    tx.commit().await?;

    let (mut posts, _) = render(&call, &w, &[mid]).await?;
    let mut out = json!({"post": posts.remove(0)});
    out["linked"] = linked(&call, &w, &[(&out, response)]).await?;
    call.answer::<T>(out)
}

/// A request's block as protobuf JSON.
fn as_json(b: Option<&pointman_types::pb::Block>) -> Result<Value, ApiError> {
    let b = b.ok_or_else(|| ApiError::to_python("no block (protovalidate's 422)"))?;
    serde_json::to_value(b).map_err(|_| ApiError::to_python("a block that isn't protobuf JSON"))
}

/// A BlockRef's id, or None.
fn ref_id(r: Option<&pointman_types::pb::BlockRef>) -> Option<String> {
    r.map(|r| r.id.clone())
}

/// UpdatePost: the post's blocks replaced whole; a block given with its id keeps it.
pub async fn update_post(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdatePostRequest = call.parse(given)?;
    let blocks = req.blocks.iter().map(|b| as_json(Some(b))).collect::<Result<Vec<_>, _>>()?;
    let post = req.post.as_option().map_or("", |p| p.id.as_str());
    if blocks.is_empty() {
        return Err(ApiError::to_python("no blocks (protovalidate's 422)"));
    }
    // a node's edit for an extension (Python's, or its 403 for anyone else), and links replaced (EXT-231)
    if req.as_extension.is_set() || !req.links.is_empty() {
        return Err(ApiError::to_python("an extension's edit, or its links replaced (EXT-231)"));
    }
    let response = "pointman.v1.UpdatePostResponse";
    change::<pointman_types::pb::UpdatePostResponse>(call, &req.workspace, post, Edit::Whole(blocks), response).await
}

/// CreateBlock: a new block after another (in that one's list), or first in the post.
pub async fn create_block(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreateBlockRequest = call.parse(given)?;
    let block = as_json(req.block.as_option())?;
    if id_of(&block).is_some_and(|i| !i.is_empty()) {
        return Err(ApiError::to_python("a new block with an id (Python's 422)"));
    }
    let post = req.post.as_option().map_or("", |p| p.id.as_str());
    let edit = Edit::Create { after: ref_id(req.after.as_option()), block };
    change::<pointman_types::pb::CreateBlockResponse>(
        call,
        &req.workspace,
        post,
        edit,
        "pointman.v1.CreateBlockResponse",
    )
    .await
}

/// UpdateBlock: a block replaced, its id saying which; a stack sent with no children keeps its own.
pub async fn update_block(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::UpdateBlockRequest = call.parse(given)?;
    let block = as_json(req.block.as_option())?;
    if id_of(&block).is_none_or(str::is_empty) {
        return Err(ApiError::to_python("a block with no id (Python's 422)"));
    }
    let post = req.post.as_option().map_or("", |p| p.id.as_str());
    let edit = Edit::Update(block);
    change::<pointman_types::pb::UpdateBlockResponse>(
        call,
        &req.workspace,
        post,
        edit,
        "pointman.v1.UpdateBlockResponse",
    )
    .await
}

/// DeleteBlock: a block removed with its children; never the post's last.
pub async fn delete_block(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::DeleteBlockRequest = call.parse(given)?;
    let post = req.post.as_option().map_or("", |p| p.id.as_str());
    let edit = Edit::Delete(ref_id(req.block.as_option()).unwrap_or_default());
    change::<pointman_types::pb::DeleteBlockResponse>(
        call,
        &req.workspace,
        post,
        edit,
        "pointman.v1.DeleteBlockResponse",
    )
    .await
}

/// MoveBlock: a block put after another (into that one's list), or first among its own.
pub async fn move_block(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::MoveBlockRequest = call.parse(given)?;
    let post = req.post.as_option().map_or("", |p| p.id.as_str());
    let edit =
        Edit::Move { block: ref_id(req.block.as_option()).unwrap_or_default(), after: ref_id(req.after.as_option()) };
    change::<pointman_types::pb::MoveBlockResponse>(call, &req.workspace, post, edit, "pointman.v1.MoveBlockResponse")
        .await
}
