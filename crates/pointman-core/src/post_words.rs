//! What a post's words name besides its references (text_refs.rs): who it mentions (board.post's `mentions` rows,
//! board.slugged then mentioned_handles then member_by_handle) and the board files a pasted link attaches
//! (board.linked_assets, v1/files.py member_sees_file). Each reads over a connection or a transaction, so a caller
//! checks before its write as well as inside it. text_refs::python_only covers these words too: past it, nothing
//! here hands over.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use deadpool_postgres::GenericClient;
use fancy_regex::Regex;

use crate::error::ApiError;
use crate::text_refs::{gave_up, re, shown_mentions, shown_names, ASSET_LINK, MENTION, VERSION};
use crate::Timed;

/// board.CODE: `code` and ``` blocks show a handle without mentioning it.
static CODE: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)(`+).*?\1"));
/// v1/files.py UPLOADS: where uploads live in a workspace's "board" project.
const UPLOADS: &str = "board/uploads/";

/// board.slugged's substitution: each `@Shown Name` as its `@handle`.
fn slug_with(names: &[(String, String)], text: &str) -> Result<String, ApiError> {
    let Some(p) = shown_mentions(names) else { return Ok(text.to_string()) };
    let handle: HashMap<String, &str> = names.iter().map(|(n, h)| (n.to_lowercase(), h.as_str())).collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in p.captures_iter(text) {
        let m = m.map_err(gave_up)?;
        let all = m.get(0).unwrap();
        out.push_str(&text[at..all.start()]);
        out.push('@');
        out.push_str(handle.get(&m[1].to_lowercase()).copied().unwrap_or(&m[1]));
        at = all.end();
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// board.slugged: `text` with each `@Shown Name` of the workspace's written as its `@handle`.
pub async fn slugged(db: &Timed<impl GenericClient>, ws: i64, text: &str) -> Result<String, ApiError> {
    if text.is_empty() || !text.contains('@') {
        return Ok(text.to_string());
    }
    slug_with(&shown_names(db, ws).await?, text)
}

/// board.mentioned_handles: the handles a text @mentions, lowercased, those in code left out (sorted: Python's is a
/// set, in no order).
pub fn mentioned_handles(body: &str) -> Result<BTreeSet<String>, ApiError> {
    let mut text = String::with_capacity(body.len());
    let mut at = 0;
    for m in CODE.find_iter(body) {
        let m = m.map_err(gave_up)?;
        text.push_str(&body[at..m.start()]);
        text.push(' ');
        at = m.end();
    }
    text.push_str(&body[at..]);
    let mut out = BTreeSet::new();
    for m in MENTION.captures_iter(&text) {
        out.insert(m.map_err(gave_up)?[1].to_lowercase());
    }
    Ok(out)
}

/// The members a post's words mention, as board.post inserts them into `mentions`: shown names slugged, handles
/// outside code, each that's a member (anywhere: member_by_handle). The author is among them when they mention
/// themselves; the caller drops them. In handle order.
pub async fn mentioned(db: &Timed<impl GenericClient>, ws: i64, body: &str) -> Result<Vec<i64>, ApiError> {
    let mut out = vec![];
    for handle in mentioned_handles(&slugged(db, ws, body).await?)? {
        if let Some(r) = db.query_opt("SELECT id FROM members WHERE handle = $1", &[&handle]).await? {
            let id: i64 = r.get(0);
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    Ok(out)
}

/// The (file, version) each board-file link in a text names, in order, before they're looked up.
fn asset_links(text: &str) -> Result<Vec<(i64, Option<i64>)>, ApiError> {
    let int = |s: &str| s.parse::<i64>().map_err(|_| ApiError::new(500, "internal", "a file number past 64 bits"));
    let mut out = vec![];
    for m in ASSET_LINK.captures_iter(text) {
        let m = m.map_err(gave_up)?;
        let asset = int(m.get(1).or(m.get(3)).unwrap().as_str())?;
        let version = match (m.get(2).filter(|q| !q.as_str().is_empty()), m.get(4)) {
            (Some(q), _) => match VERSION.captures(q.as_str()).map_err(gave_up)? {
                Some(v) => Some(int(&v[1])?),
                None => None,
            },
            (None, Some(v)) => Some(int(v.as_str())?),
            (None, None) => None,
        };
        out.push((asset, version));
    }
    Ok(out)
}

/// board.linked_assets: (file, version) for each board-file link in a text whose file exists, once each; a version
/// that isn't the file's is dropped.
pub async fn linked_assets(db: &Timed<impl GenericClient>, body: &str) -> Result<Vec<(i64, Option<i64>)>, ApiError> {
    let mut out: Vec<(i64, Option<i64>)> = vec![];
    for (asset, mut version) in asset_links(body)? {
        if db.query_opt("SELECT 1 FROM assets WHERE id = $1", &[&asset]).await?.is_none() {
            continue;
        }
        if let Some(v) = version.filter(|v| *v != 0) {
            // a version of 0 is kept without a look, as Python's `if version_id and …` keeps it
            let sql = "SELECT 1 FROM versions WHERE id = $1 AND asset_id = $2";
            if db.query_opt(sql, &[&v, &asset]).await?.is_none() {
                version = None;
            }
        }
        if out.iter().all(|(a, _)| *a != asset) {
            out.push((asset, version));
        }
    }
    Ok(out)
}

/// v1/files.py member_sees_file: whether a member may see a file, in a workspace they're in. A machine's own member
/// (a robot) sees every file there, as its node does; anyone else sees their own uploads, files on a post they can
/// read, and files published there and never posted.
pub async fn member_sees_file(db: &Timed<impl GenericClient>, member: i64, asset: i64) -> Result<bool, ApiError> {
    let Some(m) = db.query_opt("SELECT handle, kind FROM members WHERE id = $1", &[&member]).await? else {
        return Ok(false);
    };
    let (handle, kind): (String, Option<String>) = (m.get(0), m.get(1));
    let node = kind.as_deref() == Some("robot");
    let mine = format!("{UPLOADS}{handle}/");
    let sql = "SELECT 1 FROM assets a JOIN projects p ON p.id = a.project_id WHERE a.id = $1 \
               AND p.workspace_id IN (SELECT workspace_id FROM workspace_members WHERE member_id = $2) \
               AND ($3 OR substr(a.path, 1, char_length($4::text)) = $4 \
                    OR EXISTS (SELECT 1 FROM message_attachments x JOIN messages m ON m.id = x.message_id \
                               JOIN channels c ON c.id = m.channel_id \
                               WHERE x.asset_id = a.id AND m.deleted = 0 AND (c.kind = 'channel' \
                                     OR c.id IN (SELECT channel_id FROM channel_members WHERE member_id = $2))) \
                    OR (substr(a.path, 1, char_length($5::text)) != $5 \
                        AND NOT EXISTS (SELECT 1 FROM message_attachments x WHERE x.asset_id = a.id)))";
    Ok(db.query_opt(sql, &[&asset, &member, &node, &mine, &UPLOADS]).await?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<(String, String)> {
        vec![("Atlas [Grokbot]".into(), "atlas-grokbot".into()), ("Atlas".into(), "atlas".into())]
    }

    #[test]
    fn shown_names_become_handles() {
        let text = "@Atlas [Grokbot] and @atlas [GROKBOT], @Atlas, a@Atlas [Grokbot], @Atlasx, `@Atlas`";
        assert_eq!(
            slug_with(&names(), text).unwrap(),
            "@atlas-grokbot and @atlas-grokbot, @atlas, a@Atlas [Grokbot], @Atlasx, `@atlas`"
        );
        assert_eq!(slug_with(&[], "@Atlas [Grokbot]").unwrap(), "@Atlas [Grokbot]");
    }

    #[test]
    fn handles_outside_code() {
        // test_board.py: "Can you re-light the set? @scene"; board.CODE: `@scene` doesn't wake Scene
        let got =
            mentioned_handles("Can you re-light the set? @Scene @editor, `@nobody` ``a ` @x`` from:@y me@z").unwrap();
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["editor", "scene"]);
        assert!(mentioned_handles("```\n@scene\n```").unwrap().is_empty());
        assert_eq!(mentioned_handles("`@a @b").unwrap().into_iter().collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn file_links() {
        let text = "pointman://asset/12?v=34&t=81.5 messageboard://asset/file_7 dailies://asset/5?t=1&v=6 \
                    https://x.dev/#asset-9-v10 /#asset-11 pointman://asset/3? pointman://asset/x";
        assert_eq!(
            asset_links(text).unwrap(),
            [(12, Some(34)), (7, None), (5, Some(6)), (9, Some(10)), (11, None), (3, None)]
        );
    }
}
