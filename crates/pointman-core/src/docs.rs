//! DocService (docs_service.proto) as Python's core answers it: typed/docs.py over server/v1/docs.py and docs.py.
//! The developer docs' pages, the index first (a link to a doc on GitHub opens its page in the app), and publishing
//! them again: one `docs.publish` job for main, which a node with the repo builds and publishes.

use serde_json::{json, Value};

use crate::error::ApiError;
use crate::workspace::{invalid, rules};
use crate::{now, py, stamp, Call};

/// docs.py KIND.
const KIND: &str = "docs.publish";

/// ListDocs: each doc's page, its source on GitHub (docs.py `github_url`) and the commit it was built from.
pub async fn list_docs(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::ListDocsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    let rows = call
        .db
        .query(
            "SELECT name, title, source, repo, url, commit_sha, published_at FROM docs_pages \
             WHERE workspace_id = $1 ORDER BY name = 'index' DESC, name",
            &[&w.id],
        )
        .await?;
    let mut docs = vec![];
    for r in rows {
        let mut d = json!({"name": r.get::<_, String>(0), "pageUrl": r.get::<_, String>(4),
                           "publishedAt": stamp(r.get(6))});
        // as typed/docs.py copies them: only when not empty
        let text = |i: usize| r.get::<_, Option<String>>(i).filter(|s| !s.is_empty());
        if let Some(t) = text(1) {
            d["title"] = t.into();
        }
        if let Some(source) = text(2) {
            d["githubUrl"] = format!("https://github.com/{}/blob/main/{source}", r.get::<_, String>(3)).into();
            d["source"] = source.into();
        }
        if let Some(c) = text(5) {
            d["commit"] = c.into();
        }
        docs.push(d);
    }
    call.answer::<pointman_types::pb::ListDocsResponse>(json!({"docs": docs}))
}

/// PublishDocs: a `docs.publish` job for main, as the owner (docs.py `queue`), with what's published so far, so only
/// changed pages go again; a job already waiting is moved to it instead. Not a guest's.
pub async fn publish_docs(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::PublishDocsRequest = call.parse(given)?;
    let mut found = vec![];
    rules(&mut found, "workspace", &req.workspace);
    invalid(found)?;
    let w = call.workspace(&req.workspace).await?;
    if w.role == "guest" {
        return Err(ApiError::forbidden("guests can't publish the docs"));
    }
    // db.owner_member: MB_OWNER's handle, else the first person; one it would make first is Python's
    let owner = match std::env::var("MB_OWNER").ok().map(|h| h.trim_start_matches('@').to_lowercase()) {
        Some(h) if !h.is_empty() => call.db.query_opt("SELECT handle FROM members WHERE handle = $1", &[&h]).await?,
        _ => call.db.query_opt("SELECT handle FROM members WHERE kind = 'human' ORDER BY id LIMIT 1", &[]).await?,
    };
    let owner: String = owner.ok_or_else(|| ApiError::to_python("the board's owner isn't a member yet"))?.get(0);
    let repo = std::env::var("MB_DOCS_REPO").ok().unwrap_or_else(|| "pointman-ai/pointman".into());
    let p = call.p.clone();
    let tx = call.write().await?;
    let rows = tx
        .query(
            "SELECT name, url, space, sha FROM docs_pages WHERE workspace_id = $1 ORDER BY name = 'index' DESC, name",
            &[&w.id],
        )
        .await?;
    let pages: serde_json::Map<String, Value> = rows
        .iter()
        .map(|r| {
            let page = json!({"url": r.get::<_, String>(1), "space": r.get::<_, Option<String>>(2),
                              "sha": r.get::<_, Option<String>>(3)});
            (r.get::<_, String>(0), page)
        })
        .collect();
    let params = py::dumps(&json!({"repo": repo, "commit": "main", "person": owner, "pages": pages}), true);
    let t = now();
    let waiting = tx
        .query_opt(
            "SELECT id FROM requests WHERE kind = $1 AND status = 'queued' AND workspace_id = $2 ORDER BY id LIMIT 1",
            &[&KIND, &w.id],
        )
        .await?;
    let job: i64 = match waiting {
        Some(r) => {
            let id: i64 = r.get(0);
            tx.execute("UPDATE requests SET params = $1, updated_at = $2 WHERE id = $3", &[&params, &t, &id]).await?;
            id
        }
        None => tx
            .query_one(
                "INSERT INTO requests (kind, params, created_by, member_id, workspace_id, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $6) RETURNING id",
                &[&KIND, &params, &p.handle, &p.member_id, &w.id, &t],
            )
            .await?
            .get(0),
    };
    tx.commit().await?;
    call.answer::<pointman_types::pb::PublishDocsResponse>(json!({"job": {"id": format!("job_{job}")}}))
}
