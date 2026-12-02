//! ThemeService (themes_service.proto) as Python's core answers it: typed/themes.py over server/themes.py. A person's
//! own theme files, one row each, with one version for all of them; each file checked against themes/schema.toml
//! (pointman-themes, the node's checks too), and never a built-in theme's id.

use std::collections::BTreeSet;
use std::path::Path;

use deadpool_postgres::GenericClient;
use pointman_themes::{check_theme, Schema};
use pointman_types::pb;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::{audit, members, now, stamp, Call};

const MAX_THEMES: i64 = 50; // a person's
const MAX_TOTAL: i64 = 2 << 20; // all of a person's: their list stays one answer to a node (themes.py MAX_TOTAL)

/// The built-in themes' ids and their schema, read at start from the themes folder (`--themes`, ./themes).
pub struct Files {
    schema: Schema,
    builtin: BTreeSet<String>,
}

impl Files {
    pub fn read(dir: &Path) -> anyhow::Result<Files> {
        let text = std::fs::read_to_string(dir.join("schema.toml")).map_err(|e| {
            anyhow::anyhow!("{}: {e}: the built-in themes' folder is --themes", dir.join("schema.toml").display())
        })?;
        let schema = Schema::parse(&text).map_err(anyhow::Error::msg)?;
        let builtin = std::fs::read_dir(dir)?
            .flatten()
            .filter_map(|e| e.file_name().to_str()?.strip_suffix(".toml").map(String::from))
            .filter(|id| id != "schema")
            .collect();
        Ok(Files { schema, builtin })
    }
}

/// A person's themes (themes.get): their version, each file by id, and when and by whom (a handle) they last changed.
struct Kept {
    version: i64,
    files: Vec<(String, String, f64)>,
    updated_at: Option<f64>,
    by: Option<String>,
}

async fn kept(db: &crate::Timed<impl GenericClient>, me: i64) -> Result<Kept, ApiError> {
    let row = db
        .query_opt(
            "SELECT version, updated_at, (SELECT handle FROM members WHERE id = updated_by) FROM person_themes \
             WHERE member_id = $1",
            &[&me],
        )
        .await?;
    let files = db
        .query("SELECT id, toml, updated_at FROM person_theme_files WHERE member_id = $1 ORDER BY id", &[&me])
        .await?;
    let mut files: Vec<(String, String, f64)> = files.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    files.sort_by(|a, b| a.0.cmp(&b.0)); // by code point, as Python sorts them
    Ok(Kept {
        version: row.as_ref().map_or(0, |r| r.get(0)),
        files,
        updated_at: row.as_ref().map(|r| r.get(1)),
        by: row.and_then(|r| r.get(2)),
    })
}

fn theme((id, toml, at): &(String, String, f64)) -> Value {
    json!({"id": id, "toml": toml, "updatedAt": stamp(*at)})
}

/// A page of the caller's themes by id, as ListThemes answers it: after `after`, at most `limit` (100 at most).
async fn listed(call: &Call, page: Option<&pb::PageRequest>) -> Result<Value, ApiError> {
    let (after, limit) = (page.and_then(|p| p.after.clone()), page.and_then(|p| p.limit).unwrap_or(100));
    if !(1..=100).contains(&limit) {
        return Err(ApiError::new(422, "invalid_request", "page.limit: from 1 to 100"));
    }
    let Kept { version, files, updated_at, by } = kept(&call.db, call.p.member_id).await?;
    let (ids, summaries) = members(call, by.iter().map(String::as_str)).await?;
    let after: Vec<_> = files.iter().filter(|f| after.as_ref().is_none_or(|a| f.0 > *a)).collect();
    let mut out = json!({
        "themes": after.iter().take(limit as usize).map(|f| theme(f)).collect::<Vec<_>>(),
        "version": version,
        "linked": {"members": summaries},
    });
    if let Some(at) = updated_at {
        out["updatedAt"] = stamp(at).into();
    }
    if let Some(id) = by.and_then(|h| ids.get(&h).cloned()) {
        out["updatedBy"] = json!({"id": id});
    }
    if after.len() > limit as usize {
        out["page"] = json!({"next": after[limit as usize - 1].0});
    }
    Ok(out)
}

/// ListThemes: the caller's own themes, each its whole file, by id.
pub async fn list_themes(call: Call, req: Value) -> Result<Value, ApiError> {
    let req: pb::ListThemesRequest = call.parse(req)?;
    let out = listed(&call, req.page.as_option()).await?;
    call.answer::<pb::ListThemesResponse>(out)
}

/// The id rule every theme request has (ThemeRef's pattern), then the version's.
fn rules(id: &str, version: i32) -> Vec<(&'static str, String)> {
    let mut broken = vec![];
    if !pointman_themes::is_id(id) {
        broken.push(("theme.id", "does not match regex pattern `^[a-z][a-z0-9-]{1,31}$`".into()));
    }
    if version < 0 {
        broken.push(("version", "must be greater than or equal to 0".into()));
    }
    broken
}

/// UpdateTheme: one of the caller's themes added or changed, if `version` is the one they read.
pub async fn update_theme(mut call: Call, req: Value) -> Result<Value, ApiError> {
    let req: pb::UpdateThemeRequest = call.parse(req)?;
    let mut broken = rules(&req.theme.id, req.version);
    match req.toml.chars().count() {
        0 => broken.push(("toml", "must be at least 1 characters".into())),
        n if n > 65536 => broken.push(("toml", "must be at most 65536 characters".into())),
        _ => {}
    }
    if !broken.is_empty() {
        return Err(call.violations(&broken));
    }
    let id = req.theme.id.clone();
    let problems = check_theme(&id, &req.toml, &call.themes.schema, |id| call.themes.builtin.contains(id));
    if let Some(first) = problems.first() {
        let more = if problems.len() > 1 { format!(" (and {} more)", problems.len() - 1) } else { String::new() };
        let mut e = ApiError::bad(format!("{id}.toml: {first}{more}"));
        let said = problems.iter().map(|p| json!({"path": p.path, "line": p.line, "message": p.message}));
        e.more.insert("problems".into(), said.collect());
        return Err(e);
    }
    saved(&mut call, &id, req.version, Some(&req.toml)).await?;
    let Kept { version, files, by, .. } = kept(&call.db, call.p.member_id).await?;
    let Some(file) = files.iter().find(|f| f.0 == id) else {
        return Err(ApiError::new(404, "not_found", "no such theme"));
    };
    let (_, summaries) = members(&call, by.iter().map(String::as_str)).await?;
    let out = json!({"theme": theme(file), "version": version, "linked": {"members": summaries}});
    call.answer::<pb::UpdateThemeResponse>(out)
}

/// DeleteTheme: one of the caller's themes deleted, if `version` is the one they read.
pub async fn delete_theme(mut call: Call, req: Value) -> Result<Value, ApiError> {
    let req: pb::DeleteThemeRequest = call.parse(req)?;
    let broken = rules(&req.theme.id, req.version);
    if !broken.is_empty() {
        return Err(call.violations(&broken));
    }
    saved(&mut call, &req.theme.id, req.version, None).await?;
    let version = kept(&call.db, call.p.member_id).await?.version;
    call.answer::<pb::DeleteThemeResponse>(json!({"version": version}))
}

/// themes.save, with a conflict's `current` as ListThemes says it.
async fn saved(call: &mut Call, id: &str, version: i32, text: Option<&str>) -> Result<(), ApiError> {
    let Err(mut e) = save(call, id, version.into(), text).await else { return Ok(()) };
    if e.status == 409 {
        let current = listed(call, None).await?;
        e.more.insert("current".into(), call.typed::<pb::ListThemesResponse>(current)?);
    }
    Err(e)
}

/// The theme `id` set to `text` (None: deleted) in one transaction, if `version` is the one read: its own row, the
/// version moved on, and an audit row saying which. The same file again changes nothing.
async fn save(call: &mut Call, id: &str, version: i64, text: Option<&str>) -> Result<(), ApiError> {
    let me = call.p.member_id;
    let tx = call.write().await?;
    let row = tx.query_opt("SELECT version FROM person_themes WHERE member_id = $1 FOR UPDATE", &[&me]).await?;
    let now_at: i64 = row.as_ref().map_or(0, |r| r.get(0));
    if now_at != version {
        let said = format!("your themes are at version {now_at} now: read them again");
        return Err(ApiError::new(409, "conflict", said));
    }
    let was = tx.query_opt("SELECT toml FROM person_theme_files WHERE member_id = $1 AND id = $2", &[&me, &id]).await?;
    let was: Option<String> = was.map(|r| r.get(0));
    let t = now();
    match text {
        None if was.is_none() => return Err(ApiError::new(404, "not_found", format!("you have no theme called {id}"))),
        None => _ = tx.execute("DELETE FROM person_theme_files WHERE member_id = $1 AND id = $2", &[&me, &id]).await?,
        Some(text) if was.as_deref() == Some(text) => return Ok(()),
        Some(text) => {
            let count = "SELECT count(*) FROM person_theme_files WHERE member_id = $1";
            if was.is_none() && tx.query_one(count, &[&me]).await?.get::<_, i64>(0) >= MAX_THEMES {
                let said = format!("you have {MAX_THEMES} themes, the most there can be: delete one first");
                return Err(ApiError::bad(said));
            }
            let others = "SELECT COALESCE(sum(octet_length(toml)), 0) FROM person_theme_files \
                          WHERE member_id = $1 AND id <> $2";
            let total = tx.query_one(others, &[&me, &id]).await?.get::<_, i64>(0) + text.len() as i64;
            if total > MAX_TOTAL {
                let said = format!(
                    "your themes would come to {} KB, over the {} MB there can be: make room first",
                    total / 1024,
                    MAX_TOTAL >> 20
                );
                return Err(ApiError::bad(said));
            }
            tx.execute(
                "INSERT INTO person_theme_files (member_id, id, toml, updated_at) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (member_id, id) DO UPDATE SET toml = excluded.toml, updated_at = excluded.updated_at",
                &[&me, &id, &text, &t],
            )
            .await?;
        }
    }
    let sql = if row.is_none() {
        "INSERT INTO person_themes (member_id, version, updated_at, updated_by) VALUES ($1, 1, $2, $1)"
    } else {
        "UPDATE person_themes SET version = version + 1, updated_at = $2, updated_by = $1 WHERE member_id = $1"
    };
    tx.execute(sql, &[&me, &t]).await?;
    audit(&tx, me, "themes.set", &format!("member:{me}"), json!({"theme": id, "deleted": text.is_none()})).await?;
    tx.commit().await?;
    Ok(())
}
