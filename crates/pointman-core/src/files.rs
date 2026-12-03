//! File cards (files.proto's FileSummary), as typed/convert.py `linked` makes them over app.py's `versions_out` and
//! conversations.py `attached_file`: each file the reader may see in the workspace (files.py `seen_where`), at its
//! latest version and at each version a message pins, with every rendition's signed link.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::bucket::STREAM_TTL;
use crate::error::ApiError;
use crate::linked::duration;
use crate::workspace::Workspace;
use crate::Call;

const THUMB_ROLES: [&str; 2] = ["thumb", "poster"];
const RESIZABLE: [&str; 6] = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/tiff", "image/bmp"];
/// Big media a bucket serves straight to players (app.py STREAM_ROLES): with s3 storage Python signs the bucket's own
/// link for those over its blob cache's limit (`max_blob`).
const STREAM_ROLES: [&str; 5] = ["video", "audio", "usdz", "document", "file"];
const UPLOADS: &str = "board/uploads/";

/// app.py's blob cache with s3 storage: files up to CACHE_MAX_BLOB_MB (16 MiB unless set) are served by the core
/// itself, so only bigger ones get a stream link.
fn max_blob() -> i64 {
    let mb = crate::me::env("CACHE_MAX_BLOB_MB").and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(16.0);
    (mb * (1 << 20) as f64) as i64
}

fn number(id: &str) -> Option<i64> {
    id.rsplit_once('_').and_then(|(_, n)| n.parse().ok())
}

/// The cards of `files` (file_N), and of the versions `pinned` names ((file_N, ver_N)), that the reader may see.
pub async fn summaries(
    call: &Call,
    w: &Workspace,
    files: &BTreeSet<String>,
    pinned: &BTreeSet<(String, String)>,
) -> Result<Vec<Value>, ApiError> {
    let ids: Vec<i64> = files.iter().filter_map(|f| number(f)).collect::<BTreeSet<_>>().into_iter().collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let mut pins: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for (f, v) in pinned {
        if let (Some(f), Some(v)) = (number(f), number(v)) {
            pins.entry(f).or_default().insert(v);
        }
    }
    let mine = format!("{UPLOADS}{}/", call.p.handle);
    let rows = call
        .db
        .query(
            "SELECT a.id, a.title, a.kind, a.latest_version_id FROM assets a JOIN projects p ON p.id = a.project_id \
             WHERE a.id = ANY($1) AND p.workspace_id = $2 AND (substr(a.path, 1, $3) = $4 \
               OR EXISTS (SELECT 1 FROM message_attachments x JOIN messages m ON m.id = x.message_id \
                          JOIN channels c ON c.id = m.channel_id \
                          WHERE x.asset_id = a.id AND m.deleted = 0 AND (c.kind = 'channel' \
                                OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $5))) \
               OR (substr(a.path, 1, $6) != $7 AND NOT EXISTS (SELECT 1 FROM message_attachments x \
                                                              WHERE x.asset_id = a.id))) ORDER BY a.id",
            &[&ids, &w.id, &(mine.chars().count() as i32), &mine, &call.p.member_id, &(UPLOADS.len() as i32), &UPLOADS],
        )
        .await?;
    let assets: Vec<(i64, String, String, Option<i64>)> =
        rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect();
    let vids: Vec<i64> = assets
        .iter()
        .flat_map(|(id, _, _, latest)| latest.iter().copied().chain(pins.get(id).into_iter().flatten().copied()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut versions: BTreeMap<i64, (i64, i64)> = BTreeMap::new(); // id -> (asset, number)
    let mut renditions: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    let mut pages: BTreeMap<i64, String> = BTreeMap::new();
    if !vids.is_empty() {
        for r in call.db.query("SELECT id, asset_id, number FROM versions WHERE id = ANY($1)", &[&vids]).await? {
            versions.insert(r.get(0), (r.get(1), r.get(2)));
        }
        let rows = call
            .db
            .query(
                "SELECT version_id, role, name, path, mime, size, width, height, duration, sha256 FROM files \
                 WHERE version_id = ANY($1) ORDER BY id",
                &[&vids],
            )
            .await?;
        let s3 = std::env::var("MB_STORAGE").ok().as_deref() == Some("s3");
        let max_blob = max_blob();
        for r in rows {
            let (vid, role, name, path, mime): (i64, String, String, Option<String>, Option<String>) =
                (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
            let (size, width, height, dur, sha): (Option<i64>, Option<i64>, Option<i64>, Option<f64>, String) =
                (r.get(5), r.get(6), r.get(7), r.get(8), r.get(9));
            if role == "page" && !pages.contains_key(&vid) {
                pages.insert(vid, call.core.page_url(vid, path.as_deref().filter(|p| !p.is_empty()).unwrap_or(&name)));
            }
            if role == "page_file" {
                continue;
            }
            // app.py `file_out`: the bucket's own link for a big file a player streams, or Python's when this core
            // hasn't the bucket's keys
            let stream = if s3 && STREAM_ROLES.contains(&role.as_str()) && size.is_some_and(|s| s > max_blob) {
                let Some(bucket) = &call.core.bucket else {
                    return Err(ApiError::to_python("file (a bucket's stream link)"));
                };
                Some(bucket.presigned_get(&sha, mime.as_deref(), STREAM_TTL, jiff::Timestamp::now()))
            } else {
                None
            };
            let mut out = json!({"role": role, "name": name, "mime": mime.clone().unwrap_or_default(),
                                 "size": size.unwrap_or(0), "sha256": sha, "url": call.core.media_url(&sha, &name)});
            if let Some(x) = width {
                out["width"] = x.into();
            }
            if let Some(x) = height {
                out["height"] = x.into();
            }
            if let Some(d) = dur {
                out["duration"] = duration(d).into();
            }
            if let Some(url) = stream {
                out["streamUrl"] = url.into();
            }
            renditions.entry(vid).or_default().push(out);
        }
    }
    let mut out = vec![];
    for (id, title, kind, latest) in &assets {
        let extra = pins
            .get(id)
            .into_iter()
            .flatten()
            .filter(|v| Some(**v) != *latest && versions.get(v).is_some_and(|(a, _)| a == id));
        for vid in std::iter::once(*latest).chain(extra.map(|v| Some(*v))) {
            out.push(card(
                *id,
                title,
                kind,
                vid.and_then(|v| versions.get(&v).map(|(_, n)| (v, *n))),
                &renditions,
                &pages,
            ));
        }
    }
    Ok(out)
}

/// One file at one version (conversations.py `attached_file`, then convert.py `file_summary`).
fn card(
    id: i64,
    title: &str,
    kind: &str,
    version: Option<(i64, i64)>,
    renditions: &BTreeMap<i64, Vec<Value>>,
    pages: &BTreeMap<i64, String>,
) -> Value {
    let files: &[Value] = version.and_then(|(v, _)| renditions.get(&v)).map_or(&[], |f| f.as_slice());
    let role = |f: &&Value| f["role"].as_str().unwrap_or("").to_string();
    let main = files.iter().find(|f| !THUMB_ROLES.contains(&role(f).as_str())).or(files.first());
    let thumb = files.iter().find(|f| THUMB_ROLES.contains(&role(f).as_str()));
    let shown = thumb.or(main.filter(|m| role(m) == "image"));
    let mut s = json!({"id": format!("file_{id}"), "name": title, "kind": kind, "renditions": files});
    if let Some(f) = shown {
        let url = f["url"].as_str().unwrap_or("");
        let resizable = RESIZABLE.contains(&f["mime"].as_str().unwrap_or(""));
        s["thumbUrl"] = if resizable { format!("{url}&w=640") } else { url.to_string() }.into();
    }
    if let Some((v, n)) = version {
        s["version"] = json!({"id": format!("ver_{v}")});
        s["number"] = n.into();
        if let Some(p) = pages.get(&v) {
            s["pageUrl"] = p.clone().into();
        }
    }
    if let Some(m) = main.filter(|m| !m["url"].as_str().unwrap_or("").is_empty()) {
        s["main"] = m.clone();
    }
    s
}
