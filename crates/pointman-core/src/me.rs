//! MeService (you_service.proto) as Python's core answers it: typed/you.py over server/v1/people.py, board.py's
//! rename and set_description, and pairing.py. Your own calls, outside any workspace. UpdateAvatar (Pillow's resize
//! and WebP) and GenerateAvatar (OpenAI) stay Python's; so does a new handle (board.rename rewrites old posts'
//! mentions, and may queue a machine's rename_agent job).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::{now, stamp, Call};

const HANDLE_MAX: usize = 32;
const NAME_MAX: usize = 64;
const DESCRIPTION_MAX: usize = 600;
const CODE_MINUTES: f64 = 10.0;
const MAX_OPEN: i64 = 5;

/// Python's str.strip(): its whitespace is Unicode's, plus the four information separators (\x1c to \x1f).
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// Python's `a // b` for floats (floatobject.c float_floor_div), so a day boundary falls where Python's does.
fn floor_div(a: f64, b: f64) -> f64 {
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && ((b < 0.0) != (m < 0.0)) {
        div -= 1.0;
    }
    if div == 0.0 {
        return 0.0;
    }
    let floor = div.floor();
    if div - floor > 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// urllib's `quote(text, safe='')`: everything but letters, digits and `_.-~` as %XX of its UTF-8.
fn quote_all(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// board.slug_of: the handle a shown name stands for, lowercased, brackets dropped, the rest joined with -.
fn slug_of(shown: &str) -> String {
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9_]+").unwrap());
    let lower = shown.to_lowercase().replace(['[', ']', '(', ')'], "");
    OTHER.replace_all(&lower, "-").trim_matches('-').to_string()
}

/// board.SHOWN, whole: a letter or digit, then letters, digits, `_.()[]-` and single spaces.
fn shown(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    let part = |x: char| x.is_ascii_alphanumeric() || "_.()[]-".contains(x);
    c.first().is_some_and(|f| f.is_ascii_alphanumeric())
        && (1..c.len()).all(|i| part(c[i]) || (c[i] == ' ' && c.get(i + 1) != Some(&' ')))
}

/// board.rename's checks before it reads the member: the handle it asks for and the display name, or its refusal.
fn renamed(handle: &str, name: Option<&str>) -> Result<(String, String), String> {
    static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9_-]*$").unwrap());
    static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,31}$").unwrap());
    static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
    let mut new = strip(handle).trim_start_matches('@').to_string();
    let mut name = name.map(String::from);
    if new != new.to_lowercase() || !SLUG.is_match(&new) {
        if !shown(&new) || new.chars().count() > NAME_MAX {
            return Err(format!(
                "a name is up to {NAME_MAX} letters, digits, single spaces and - _ . [ ] ( ), starting with a letter \
                 or digit"
            ));
        }
        let slug = slug_of(&new);
        name = Some(std::mem::replace(&mut new, slug));
        if new.chars().count() > HANDLE_MAX {
            return Err(format!("{} is @{new} as a handle, over {HANDLE_MAX} characters: shorten it", name.unwrap()));
        }
    }
    if !HANDLE.is_match(&new) {
        return Err(format!(
            "a name is 1-{HANDLE_MAX} lowercase letters, digits, - or _, starting with a letter or digit"
        ));
    }
    if ID_SHAPED.is_match(&new) {
        return Err(format!(
            "@{new} looks like an id (letters, _ and digits, like mem_5): a name never does, so the two can't mix"
        ));
    }
    let display = strip(name.as_deref().unwrap_or("")).to_string();
    let n = display.chars().count();
    if n > NAME_MAX {
        return Err(format!("a display name is up to {NAME_MAX} characters (this is {n})"));
    }
    Ok((new, display))
}

/// Who the caller is (people.py `me`, you.py `me_pb`): their member, their workspaces, and the app the token is.
async fn me(call: &Call) -> Result<Value, ApiError> {
    let p = &call.p;
    let m = call
        .db
        .query_one("SELECT handle, name, description, avatar_sha FROM members WHERE id = $1", &[&p.member_id])
        .await?;
    let (handle, name, description, avatar): (String, Option<String>, Option<String>, Option<String>) =
        (m.get(0), m.get(1), m.get(2), m.get(3));
    let workspaces: Vec<Value> = call
        .db
        .query(
            "SELECT w.id, w.slug, w.name, m.role, w.trace_days FROM workspaces w \
             JOIN workspace_members m ON m.workspace_id = w.id WHERE m.member_id = $1 ORDER BY w.id",
            &[&p.member_id],
        )
        .await?
        .iter()
        .map(|r| {
            let role = match r.get::<_, Option<String>>(3).as_deref() {
                Some("owner") => Some("ROLE_OWNER"),
                Some("admin") => Some("ROLE_ADMIN"),
                Some("member") => Some("ROLE_MEMBER"),
                Some("guest") => Some("ROLE_GUEST"),
                Some("agent") => Some("ROLE_AGENT"),
                _ => None,
            };
            json!({"id": format!("ws_{}", r.get::<_, i64>(0)), "slug": r.get::<_, String>(1),
                   "name": r.get::<_, String>(2), "role": role, "traceDays": r.get::<_, Option<i32>>(4)})
        })
        .collect();
    let kind = match p.kind.as_str() {
        "human" => Some("KIND_PERSON"),
        "agent" => Some("KIND_AGENT"),
        "robot" => Some("KIND_ROBOT"),
        _ => None,
    };
    let mut out = json!({"id": format!("mem_{}", p.member_id), "kind": kind, "handle": handle,
                         "name": name.unwrap_or_default(), "workspaces": workspaces});
    if let Some(d) = description {
        out["description"] = d.into();
    }
    if let Some(sha) = avatar.filter(|s| !s.is_empty()) {
        out["avatarUrl"] = call.core.media_url(&sha, "avatar.webp").into();
    }
    if p.token_kind.as_deref() == Some("app") {
        let sql = "SELECT name, created_at, last_used, paired_at FROM tokens WHERE id = $1";
        if let Some(t) = call.db.query_opt(sql, &[&p.token_id]).await? {
            let mut app = json!({"id": format!("app_{}", p.token_id), "name": t.get::<_, String>(0), "current": true,
                                 "device": t.get::<_, Option<f64>>(3).is_some()});
            for (i, key) in [(1, "createdAt"), (2, "lastUsedAt")] {
                if let Some(at) = t.get::<_, Option<f64>>(i) {
                    app[key] = stamp(at).into();
                }
            }
            out["app"] = app;
        }
    }
    Ok(out)
}

/// GetMe: who this token is.
pub async fn get_me(call: Call, given: Value) -> Result<Value, ApiError> {
    let _: pointman_types::pb::GetMeRequest = call.parse(given)?;
    let me = me(&call).await?;
    call.answer::<pointman_types::pb::GetMeResponse>(json!({ "me": me }))
}

/// The update mask as Python's json_format reads it: camelCase paths as snake_case; None when Python would read
/// it otherwise than this does (a `_` it refuses in its own words, a non-ASCII capital, not a string).
fn mask(given: Option<Value>) -> Result<Vec<String>, ApiError> {
    let text = match given {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::String(s)) => s,
        Some(_) => return Err(ApiError::to_python("UpdateMe: an update mask that isn't a string")),
    };
    if text.contains('_') || !text.is_ascii() {
        return Err(ApiError::to_python("UpdateMe: an update mask with `_` or past ASCII"));
    }
    if text.is_empty() {
        return Ok(vec![]);
    }
    Ok(text
        .split(',')
        .map(|p| {
            p.chars()
                .flat_map(|c| if c.is_ascii_uppercase() { vec!['_', c.to_ascii_lowercase()] } else { vec![c] })
                .collect()
        })
        .collect())
}

/// UpdateMe: your display name and description (board.rename, board.set_description in one transaction); a handle
/// other than the one you have goes to Python.
pub async fn update_me(mut call: Call, mut given: Value) -> Result<Value, ApiError> {
    if given["changes"].get("workspaces").is_some() || given["changes"].get("app").is_some() {
        return Err(ApiError::to_python("UpdateMe: changes with workspaces or an app (their own rules)"));
    }
    let paths = mask(given.as_object_mut().and_then(|o| o.remove("updateMask").or_else(|| o.remove("update_mask"))))?;
    let req: pointman_types::pb::UpdateMeRequest = call.parse(given)?;
    let ch = &*req.changes;
    // protovalidate's rules, in the fields' order
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^mem_[1-9][0-9]*$").unwrap());
    static HANDLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.()\[\]-]*( [A-Za-z0-9_.()\[\]-]+)*$").unwrap());
    let mut broken: Vec<(&str, String)> = vec![];
    if !ch.id.is_empty() && !ID.is_match(&ch.id) {
        broken.push(("changes.id", format!("does not match regex pattern `{}`", ID.as_str())));
    }
    if !ch.handle.is_empty() {
        if ch.handle.chars().count() > 64 {
            broken.push(("changes.handle", "must be at most 64 characters".into()));
        }
        if !HANDLE.is_match(&ch.handle) {
            broken.push(("changes.handle", format!("does not match regex pattern `{}`", HANDLE.as_str())));
        }
    }
    if ch.name.chars().count() > 64 {
        broken.push(("changes.name", "must be at most 64 characters".into()));
    }
    if ch.description.as_ref().is_some_and(|d| d.chars().count() > DESCRIPTION_MAX) {
        broken.push(("changes.description", format!("must be at most {DESCRIPTION_MAX} characters")));
    }
    if !broken.is_empty() {
        return Err(call.violations(&broken));
    }
    // the change list (workspaces.given): the mask's paths, else the fields given
    let mut paths: Vec<String> = if paths.is_empty() {
        let set = [
            ("id", !ch.id.is_empty()),
            ("kind", ch.kind.to_i32() != 0),
            ("handle", !ch.handle.is_empty()),
            ("name", !ch.name.is_empty()),
            ("description", ch.description.is_some()),
            ("avatar_url", ch.avatar_url.is_some()),
        ];
        set.iter().filter(|(_, on)| *on).map(|(f, _)| f.to_string()).collect()
    } else {
        paths
    };
    paths.sort();
    paths.dedup();
    let other: Vec<&str> =
        paths.iter().map(String::as_str).filter(|p| !["handle", "name", "description"].contains(p)).collect();
    if !other.is_empty() {
        let said = format!("changes: your handle, name or description, not {}", other.join(", "));
        return Err(ApiError::new(422, "invalid_request", said));
    }
    let has = |f: &str| paths.iter().any(|p| p == f);
    for (field, value) in [("handle", &ch.handle), ("name", &ch.name)] {
        if has(field) && value.is_empty() {
            return Err(ApiError::new(422, "invalid_request", format!("changes.{field}: yours can't be empty")));
        }
    }
    let me = call.p.member_id;
    let read = "SELECT handle, name FROM members WHERE id = $1";
    // board.rename: its checks, then whether it's a new handle (Python's), else a name and its `shown` mark
    let rename = if has("handle") || has("name") {
        let row = call.db.query_one(read, &[&me]).await?;
        let (old, name): (String, Option<String>) = (row.get(0), row.get(1));
        let handle = if has("handle") { ch.handle.clone() } else { old.clone() };
        let (new, display) = renamed(&handle, has("name").then_some(ch.name.as_str())).map_err(ApiError::bad)?;
        if new != old {
            return Err(ApiError::to_python("UpdateMe: a new handle (board.rename rewrites old posts' mentions)"));
        }
        Some((handle, new, display, name))
    } else {
        None
    };
    let description = has("description").then(|| strip(ch.description.as_deref().unwrap_or("")).to_string());
    if let Some(n) = description.as_ref().map(|d| d.chars().count()).filter(|n| *n > DESCRIPTION_MAX) {
        return Err(ApiError::bad(format!(
            "a profile description is up to {DESCRIPTION_MAX} characters (this is {n})"
        )));
    }
    let tx = call.write().await?;
    if let Some((handle, new, display, read_name)) = rename {
        let row = tx.query_one(&format!("{read} FOR UPDATE"), &[&me]).await?;
        let (old, name): (String, Option<String>) = (row.get(0), row.get(1));
        if old != new || name != read_name {
            return Err(ApiError::new(409, "conflict", "your name changed while this ran: try again"));
        }
        let had = name.unwrap_or_default();
        let given = !display.is_empty() && (new != strip(&handle).trim_start_matches('@') || display != had);
        let display = if !display.is_empty() {
            display
        } else if had.is_empty() || had == old {
            new.clone()
        } else {
            had.clone()
        };
        if display != had {
            tx.execute("UPDATE members SET name = $1 WHERE id = $2", &[&display, &me]).await?;
        }
        if given || display != had {
            let mark = i32::from(given && slug_of(&display) == new);
            tx.execute("UPDATE members SET shown = $1 WHERE id = $2", &[&mark, &me]).await?;
        }
    }
    if let Some(d) = description {
        let d = (!d.is_empty()).then_some(d);
        tx.execute("UPDATE members SET description = $1 WHERE id = $2", &[&d, &me]).await?;
    }
    tx.commit().await?;
    let me = self::me(&call).await?;
    call.answer::<pointman_types::pb::UpdateMeResponse>(json!({ "me": me }))
}

/// DeleteAvatar: your initials show instead (people.py remove_avatar).
pub async fn delete_avatar(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let _: pointman_types::pb::DeleteAvatarRequest = call.parse(given)?;
    let me = call.p.member_id;
    let tx = call.write().await?;
    tx.execute("UPDATE members SET avatar_sha = NULL WHERE id = $1", &[&me]).await?;
    tx.commit().await?;
    call.answer::<pointman_types::pb::DeleteAvatarResponse>(json!({}))
}

/// GetMyProgress: your days with a post, your streak in your time zone, decisions answered and posts
/// (people.py my_progress). Invites come with sign-in: none yet.
pub async fn get_my_progress(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::GetMyProgressRequest = call.parse(given)?;
    let tz = req.utc_offset_minutes;
    if !(-840..=840).contains(&tz) {
        let said = "must be greater than or equal to -840 and less than or equal to 840";
        return Err(call.violation("utc_offset_minutes", said));
    }
    let me = call.p.member_id;
    let shift = f64::from(tz * 60);
    let mut days: Vec<i64> = call
        .db
        .query("SELECT created_at FROM messages WHERE author_id = $1 AND deleted = 0", &[&me])
        .await?
        .iter()
        .map(|r| floor_div(r.get::<_, f64>(0) + shift, 86400.0) as i64)
        .collect();
    days.sort_unstable();
    days.dedup();
    let today = floor_div(now() + shift, 86400.0) as i64;
    let mut day = if days.binary_search(&today).is_ok() { today } else { today - 1 };
    let mut streak = 0;
    while days.binary_search(&day).is_ok() {
        (streak, day) = (streak + 1, day - 1);
    }
    let counts = call
        .db
        .query_one(
            "SELECT COUNT(*) FILTER (WHERE (meta::jsonb #>> '{answer,to}') IS NOT NULL), COUNT(*), \
             (SELECT unlock_all FROM members WHERE id = $1) FROM messages WHERE author_id = $1 AND deleted = 0",
            &[&me],
        )
        .await?;
    let (answered, posts, unlock): (i64, i64, Option<i32>) = (counts.get(0), counts.get(1), counts.get(2));
    call.answer::<pointman_types::pb::GetMyProgressResponse>(json!({"myProgress": {
        "daysOnBoard": days.len(), "daysInARow": streak, "decisionsAnswered": answered, "posts": posts,
        "unlockAll": unlock.unwrap_or(0) != 0,
    }}))
}

/// A setting as Python's env() reads it: POINTMAN_, MB_, then DAILIES_.
pub(crate) fn env(name: &str) -> Option<String> {
    ["POINTMAN_", "MB_", "DAILIES_"].iter().find_map(|p| std::env::var(format!("{p}{name}")).ok())
}

/// push.py Notifier.enabled: an APNs key file with something in it, its key id and team id.
fn push_enabled() -> bool {
    let key = env("APNS_KEY").filter(|k| !k.is_empty()).and_then(|k| std::fs::read_to_string(k).ok());
    let set = |v: Option<String>| v.is_some_and(|v| !v.is_empty());
    set(key) && set(env("APNS_KEY_ID")) && set(env("APNS_TEAM_ID"))
}

/// CreatePushToken: this phone's APNs token, kept by the token (people.py register_push); again is the same as once.
pub async fn create_push_token(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let sent = given.get("pushToken").or_else(|| given.get("push_token")).is_some_and(|v| !v.is_null());
    let req: pointman_types::pb::CreatePushTokenRequest = call.parse(given)?;
    static TOPIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9.-]+$").unwrap());
    let t = &*req.push_token;
    let mut broken: Vec<(&str, String)> = vec![];
    if !sent {
        broken.push(("push_token", "value is required".into()));
    } else {
        match t.token.chars().count() {
            0..8 => broken.push(("push_token.token", "must be at least 8 characters".into())),
            401.. => broken.push(("push_token.token", "must be at most 400 characters".into())),
            _ => {}
        }
        if t.device_name.as_ref().is_some_and(|d| d.chars().count() > 100) {
            broken.push(("push_token.device_name", "must be at most 100 characters".into()));
        }
        if !(0..=2).contains(&t.environment.to_i32()) {
            broken.push(("push_token.environment", "value must be one of the defined enum values".into()));
        }
        if let Some(topic) = &t.topic {
            if topic.chars().count() > 100 {
                broken.push(("push_token.topic", "must be at most 100 characters".into()));
            }
            if !TOPIC.is_match(topic) {
                broken.push(("push_token.topic", format!("does not match regex pattern `{}`", TOPIC.as_str())));
            }
        }
    }
    if !broken.is_empty() {
        return Err(call.violations(&broken));
    }
    let development = t.environment.to_i32() == 2;
    let environment = if development { "development" } else { "production" };
    let device = t.device_name.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| call.p.name.clone());
    let (token, topic, me) = (t.token.clone(), t.topic.clone(), call.p.member_id);
    let tx = call.write().await?;
    tx.execute(
        "INSERT INTO push_devices (token, device_name, environment, member_id, created_at, topic) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (token) DO UPDATE SET device_name = excluded.device_name, \
         environment = excluded.environment, member_id = excluded.member_id, topic = excluded.topic",
        &[&token, &device, &environment, &me, &now(), &topic],
    )
    .await?;
    tx.commit().await?;
    let mut kept = json!({"token": token, "environment":
        if development { "ENVIRONMENT_DEVELOPMENT" } else { "ENVIRONMENT_PRODUCTION" }});
    if let Some(d) = &t.device_name {
        kept["deviceName"] = d.clone().into();
    }
    if let Some(topic) = topic {
        kept["topic"] = topic.into();
    }
    call.answer::<pointman_types::pb::CreatePushTokenResponse>(json!({"pushToken": kept, "enabled": push_enabled()}))
}

/// secrets.token_urlsafe(18): 18 bytes from the OS, base64url without padding.
fn token_urlsafe() -> Result<String, ApiError> {
    use base64::Engine;
    use std::io::Read;
    let mut bytes = [0u8; 18];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).map_err(|e| {
        eprintln!("urandom: {e}");
        ApiError::new(500, "internal", "core couldn't make a code")
    })?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// CreatePairing: a one-time code that signs a new device in as you, for 10 minutes (pairing.py new_code); its link
/// names this core as the request reached it (app.py base_url).
pub async fn create_pairing(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pointman_types::pb::CreatePairingRequest = call.parse(given)?;
    let name = req.pairing.name.clone();
    if name.as_ref().is_some_and(|n| n.chars().count() > 64) {
        return Err(call.violation("pairing.name", "must be at most 64 characters"));
    }
    let header = |k: &str| call.headers.get(k).map(|v| v.to_str().map(String::from));
    let (proto, host) = match (header("x-forwarded-proto"), header("x-forwarded-host").or_else(|| header("host"))) {
        (None, Some(Ok(host))) => ("http".to_string(), host),
        (Some(Ok(proto)), Some(Ok(host))) => (proto, host),
        _ => return Err(ApiError::to_python("CreatePairing: no host header, or one past ASCII")),
    };
    let (me, asked_by) = (call.p.member_id, call.p.token_id);
    let code = token_urlsafe()?;
    let hash = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(code.as_bytes()));
    let kept: Option<String> =
        Some(strip(name.as_deref().unwrap_or("")).chars().take(64).collect::<String>()).filter(|n| !n.is_empty());
    let t = now();
    let tx = call.write().await?;
    tx.execute("DELETE FROM pairings WHERE expires_at < $1", &[&(t - 86400.0)]).await?;
    let waiting: i64 = tx
        .query_one(
            "SELECT COUNT(*) FROM pairings WHERE member_id = $1 AND used_at IS NULL AND expires_at > $2",
            &[&me, &t],
        )
        .await?
        .get(0);
    if waiting >= MAX_OPEN {
        tx.commit().await?;
        let said = format!("you have {waiting} pairing codes waiting: use one, or wait {CODE_MINUTES} minutes");
        return Err(ApiError::new(429, "rate_limited", said));
    }
    let device = tx
        .query_opt("SELECT paired_at FROM tokens WHERE id = $1", &[&asked_by])
        .await?
        .is_some_and(|r| r.get::<_, Option<f64>>(0).is_some());
    let expires = t + CODE_MINUTES * 60.0;
    tx.execute(
        "INSERT INTO pairings (code_hash, member_id, name, asked_by, created_at, expires_at, device) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
        &[&hash, &me, &kept, &asked_by, &t, &expires, &i32::from(device)],
    )
    .await?;
    tx.commit().await?;
    let link = format!("pointman://pair?url={}&code={code}", quote_all(&format!("{proto}://{host}")));
    let mut out = json!({"code": code, "link": link, "expiresAt": stamp(expires)});
    if let Some(n) = name {
        out["name"] = n.into();
    }
    call.answer::<pointman_types::pb::CreatePairingResponse>(json!({ "pairing": out }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_as_board_py_checks_them() {
        // each answer is board.rename's for the same handle and name, before it reads the member
        assert_eq!(renamed("loft", Some(" Loft ")), Ok(("loft".into(), "Loft".into())));
        assert_eq!(renamed("Loft [Lights]", Some("x")), Ok(("loft-lights".into(), "Loft [Lights]".into())));
        assert_eq!(renamed("Scene", None), Ok(("scene".into(), "Scene".into())));
        let long = renamed("A Very Long Shown Name [With Brackets]", None).unwrap_err();
        assert_eq!(
            long,
            "A Very Long Shown Name [With Brackets] is @a-very-long-shown-name-with-brackets as a handle, \
                          over 32 characters: shorten it"
        );
        assert!(renamed("mem_5", None).unwrap_err().starts_with("@mem_5 looks like an id"));
        assert!(renamed("x", Some(&"n".repeat(65))).unwrap_err().ends_with("(this is 65)"));
    }

    #[test]
    fn days_and_quotes_as_python_has_them() {
        assert_eq!(floor_div(86_399.999, 86400.0), 0.0);
        assert_eq!(floor_div(-0.5, 86400.0), -1.0);
        assert_eq!(floor_div(172_800.0, 86400.0), 2.0);
        assert_eq!(quote_all("https://pointman.ai:8443"), "https%3A%2F%2Fpointman.ai%3A8443");
        assert_eq!(strip("\x1c a \u{3000}"), "a");
        assert_eq!(slug_of("Atlas [Grokbot]"), "atlas-grokbot");
    }

    #[test]
    fn reads_masks_as_json_format_does() {
        assert_eq!(mask(Some(json!("name,avatarUrl"))).unwrap(), ["name", "avatar_url"]);
        assert_eq!(mask(Some(json!("Name"))).unwrap(), ["_name"]);
        assert!(mask(Some(json!(""))).unwrap().is_empty());
        assert_eq!(mask(Some(json!("avatar_url"))).unwrap_err().code, "to_python");
        assert_eq!(token_urlsafe().unwrap().len(), 24);
    }
}
