//! DeviceService and AppService (you_service.proto) as Python's core answers them: typed/you.py over
//! server/v1/terminals.py's device keys and server/v1/people.py's apps, devices.py's keys, joins and leaves, and
//! panes.py `share`. A device is one of a person's P-256 keys, each app's own; an app is an app token of theirs.
//!
//! Python's alone, handed over before anything is written: a new device whose arrival is a push to its person's
//! devices (push.py sends it from Python's process), a join that replaces a key (devices.replace carries the old
//! key's layouts over), a signed payload serde can't read as Python's json.loads does, a page's `after` past ASCII,
//! and signing out an app with terminals open (Python's streams close them). CreateApp stays Python's (no token).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use deadpool_postgres::GenericClient;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use pointman_types::pb;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::ApiError;
use crate::machines::{audit, machine_rules};
use crate::refs::devices_of;
use crate::workspace::{decode, invalid, not_found, pattern, WORKSPACE_OF};
use crate::workspaces;
use crate::{now, py, stamp, Call};

/// What every signature covers, before the payload (devices.py PREFIX).
const PREFIX: &str = "pointman-sig-v1\n";
const CLOCK_SECONDS: f64 = 60.0;
const MAX_DEVICES: i64 = 20;
const NONCE_SECONDS: f64 = 600.0;

/// Python's `base64.b64decode(s, validate=True)`: the standard alphabet, padded, and the last character's spare bits
/// ignored (CryptoKit's are zero; Python takes any).
const B64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
);

/// A device's row, as devices.py reads `SELECT *`.
const COLS: &str =
    "id, member_id, token_id, name, public_key, fingerprint, created_at, share_panes, kind, approved_by, \
     left_at, join_signed";

struct Dev {
    id: i64,
    token_id: Option<i64>,
    name: String,
    key: String,
    fp: String,
    created_at: f64,
    shares: bool,
    kind: String,
    approved_by: Option<String>,
    left_at: Option<f64>,
    join_signed: Option<String>,
}

fn dev(r: &tokio_postgres::Row) -> Dev {
    Dev {
        id: r.get(0),
        token_id: r.get(2),
        name: r.get(3),
        key: r.get(4),
        fp: r.get(5),
        created_at: r.get(6),
        shares: r.get(7),
        kind: r.get(8),
        approved_by: r.get(9),
        left_at: r.get(10),
        join_signed: r.get(11),
    }
}

// ---------------------------------------------------------------- protovalidate's rules, in its words

static DEV_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^dev_[1-9][0-9]*$").unwrap());
static DEV_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,63}$").unwrap());
static ID_SHAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]+_[0-9]+$").unwrap());
static FINGERPRINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9A-F]{4}(-[0-9A-F]{4}){3}$").unwrap());
static APP_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^app_[1-9][0-9]*$").unwrap());

fn length(found: &mut Vec<(String, String)>, at: &str, value: &str, least: usize, most: usize) {
    match value.chars().count() {
        n if n < least => found.push((at.into(), format!("must be at least {least} characters"))),
        n if n > most => found.push((at.into(), format!("must be at most {most} characters"))),
        _ => {}
    }
}

/// Whether the request's JSON sets `field` (a message field's presence, as protovalidate's `required` reads it).
fn has(given: &Value, field: &str) -> bool {
    given.get(field).is_some_and(|v| !v.is_null())
}

/// refs.proto's DeviceRef, required: an id or a name, each of its shape, a name never shaped like an id.
fn device_ref_rules(found: &mut Vec<(String, String)>, at: &str, given: bool, r: &pb::DeviceRef) {
    if !given {
        return found.push((at.into(), "value is required".into()));
    }
    if r.id.is_empty() && r.name.is_empty() {
        return found.push((at.into(), "give its id or its name".into()));
    }
    if !r.id.is_empty() {
        pattern(found, &format!("{at}.id"), &r.id, &DEV_ID);
    }
    if !r.name.is_empty() {
        if ID_SHAPED.is_match(&r.name) {
            found.push((format!("{at}.name"), "a name is never shaped like an id".into()));
        }
        pattern(found, &format!("{at}.name"), &r.name, &DEV_NAME);
    }
}

/// people.proto's Device rules, in the order its fields are declared.
fn device_rules(found: &mut Vec<(String, String)>, at: &str, d: &pb::Device) {
    if !d.id.is_empty() {
        pattern(found, &format!("{at}.id"), &d.id, &DEV_ID);
    }
    if !d.label.is_empty() {
        length(found, &format!("{at}.label"), &d.label, 0, 64);
    }
    if let Some(by) = &d.approved_by {
        pattern(found, &format!("{at}.approved_by"), by, &FINGERPRINT);
    }
    if !d.key.is_empty() {
        length(found, &format!("{at}.key"), &d.key, 0, 200);
    }
    if !d.name.is_empty() {
        pattern(found, &format!("{at}.name"), &d.name, &DEV_NAME);
    }
    for m in &d.roots_on {
        machine_rules(found, &format!("{at}.roots_on"), Some(m));
    }
    if d.app.is_set() {
        pattern(found, &format!("{at}.app.id"), &d.app.id, &APP_ID);
    }
}

/// signed.proto's Signed, required.
fn signed_rules(found: &mut Vec<(String, String)>, given: bool, s: &pb::Signed) {
    if !given {
        return found.push(("signed".into(), "value is required".into()));
    }
    pattern(found, "signed.device", &s.device, &FINGERPRINT);
    length(found, "signed.payload", &s.payload, 1, 4096);
    length(found, "signed.signature", &s.signature, 1, 200);
}

/// A request's DeviceRef as the device's id (refs.py `resolve`): a name among a person's own devices' short names,
/// checked against an id given beside it (422); a name none has is left for the call (its id, "" without one: 404).
async fn device_id(call: &Call, r: &pb::DeviceRef) -> Result<String, ApiError> {
    if r.name.is_empty() {
        return Ok(r.id.clone());
    }
    let mut found = None;
    if call.p.kind == "human" {
        found = devices_of(&call.db, call.p.member_id).await?.into_iter().find(|d| d.name == r.name);
    }
    let Some(d) = found else {
        if r.id.is_empty() {
            return Ok(String::new());
        }
        return Err(ApiError::new(404, "not_found", format!("device: no device {}", r.name)));
    };
    let want = format!("dev_{}", d.id);
    if !r.id.is_empty() && r.id != want {
        invalid(vec![("device".into(), format!("{} is {want}, not {}", r.name, r.id))])?;
    }
    Ok(want)
}

// ---------------------------------------------------------------- devices as /v1 shows them

/// terminals.py `a_device`: only an app paired as a device (pairing.is_device).
async fn a_device(call: &Call) -> Result<(), ApiError> {
    let row = call.db.query_opt("SELECT paired_at FROM tokens WHERE id = $1", &[&call.p.token_id]).await?;
    if row.and_then(|r| r.get::<_, Option<f64>>(0)).is_none() {
        return Err(ApiError::forbidden("only an app paired as a device registers or removes device keys"));
    }
    Ok(())
}

/// devices.py `roots`: the devices pinned on these workspaces' machines, each with the machines that pinned it.
/// Not a machine's key that's waiting: a node's token alone says what it pinned (MB-1109).
async fn roots(
    db: &crate::Timed<impl GenericClient>,
    workspaces: &[i64],
) -> Result<HashMap<String, Vec<String>>, ApiError> {
    let sql = format!(
        "SELECT mc.name, d.devices FROM machine_devices d JOIN machines mc ON mc.id = d.machine_id \
         WHERE {} = ANY($1) ORDER BY mc.name",
        WORKSPACE_OF.replace("$1", "mc.id")
    );
    let waiting: HashSet<String> = db
        .query("SELECT fingerprint FROM devices WHERE kind = 'machine' AND left_at IS NOT NULL", &[])
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for r in db.query(&sql, &[&workspaces]).await? {
        let pinned: Vec<String> = serde_json::from_str(r.get(1)).unwrap_or_default();
        for fp in pinned.into_iter().filter(|fp| !waiting.contains(fp)) {
            out.entry(fp).or_default().push(r.get(0));
        }
    }
    Ok(out)
}

/// The person's view of their devices: what device_out needs beside each row.
struct Seen {
    roots: HashMap<String, Vec<String>>,
    apps: HashSet<i64>,
    short: HashMap<i64, String>,
}

async fn seen(call: &Call) -> Result<Seen, ApiError> {
    let m = call.p.member_id;
    let ws: Vec<i64> = call
        .db
        .query("SELECT workspace_id FROM workspace_members WHERE member_id = $1", &[&m])
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let apps = call.db.query("SELECT id FROM tokens WHERE member_id = $1 AND kind = 'app'", &[&m]).await?;
    Ok(Seen {
        roots: roots(&call.db, &ws).await?,
        apps: apps.iter().map(|r| r.get(0)).collect(),
        short: devices_of(&call.db, m).await?.into_iter().map(|d| (d.id, d.name)).collect(),
    })
}

/// devices.py `state`: pinned on a machine, taken out, or in.
fn state(d: &Dev, roots: &HashMap<String, Vec<String>>) -> &'static str {
    if roots.contains_key(&d.fp) {
        "STATE_ROOT"
    } else if d.left_at.is_some() {
        "STATE_WAITING"
    } else {
        "STATE_JOINED"
    }
}

/// A device as typed/you.py `device_pb` gives it, over terminals.py `device_out`.
fn device_out(call: &Call, d: &Dev, s: &Seen) -> Value {
    let kind = match d.kind.as_str() {
        "mobile" => Some("KIND_MOBILE"),
        "desktop" => Some("KIND_DESKTOP"),
        "machine" => Some("KIND_MACHINE"),
        _ => None,
    };
    let roots_on: Vec<Value> = s.roots.get(&d.fp).into_iter().flatten().map(|m| json!({"name": m})).collect();
    let mut out = json!({"id": format!("dev_{}", d.id), "label": d.name, "name": s.short.get(&d.id).cloned().unwrap_or_default(),
                         "fingerprint": d.fp, "state": state(d, &s.roots), "createdAt": stamp(d.created_at),
                         "key": d.key, "current": d.token_id == Some(call.p.token_id), "shares": d.shares,
                         "rootsOn": roots_on});
    if let Some(k) = kind {
        out["kind"] = k.into();
    }
    if let Some(by) = d.approved_by.as_ref().filter(|b| !b.is_empty()) {
        out["approvedBy"] = by.clone().into();
    }
    if let Some(t) = d.token_id.filter(|t| d.kind != "machine" && s.apps.contains(t)) {
        out["app"] = json!({"id": format!("app_{t}")});
    }
    out
}

/// One of the caller's devices, by its id (terminals.py `own_device`): 404 otherwise.
async fn own_device(call: &Call, id: &str) -> Result<Dev, ApiError> {
    let n = decode("dev", "device", id)?;
    let sql = format!("SELECT {COLS} FROM devices WHERE id = $1 AND member_id = $2");
    let row = call.db.query_opt(&sql, &[&n, &call.p.member_id]).await?;
    row.map(|r| dev(&r)).ok_or_else(|| not_found("device"))
}

/// devices.py `public_key`: base64 of a P-256 point's 65-byte X9.63 form, as its raw bytes.
fn public_key(key: &str) -> Result<Vec<u8>, ApiError> {
    let raw = B64.decode(key).ok().filter(|r| r.len() == 65 && r[0] == 4);
    raw.filter(|r| VerifyingKey::from_sec1_bytes(r).is_ok())
        .ok_or_else(|| ApiError::bad("key: a P-256 public key, base64 of its 65-byte X9.63 form"))
}

/// devices.py `fingerprint`: the first 16 hex of SHA-256 over the key's bytes, as 1A2B-3C4D-5E6F-7A8B.
fn fingerprint(raw: &[u8]) -> String {
    let h = hex::encode_upper(Sha256::digest(raw));
    [&h[0..4], &h[4..8], &h[8..12], &h[12..16]].join("-")
}

/// Python's `" ".join(name.split())`: str.split's whitespace, which has the four ASCII separators beside Unicode's.
fn words(name: &str) -> String {
    name.split(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------- DeviceService

/// ListDevices: your devices' keys, oldest first.
pub async fn list_devices(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::ListDevicesRequest = call.parse(given)?;
    let sql = format!("SELECT {COLS} FROM devices WHERE member_id = $1 ORDER BY id");
    let rows = call.db.query(&sql, &[&call.p.member_id]).await?;
    let (rows, page) = workspaces::paged(rows, &req.page, 100, 500)?;
    let s = seen(&call).await?;
    let devices: Vec<Value> = rows.iter().map(|r| device_out(&call, &dev(r), &s)).collect();
    call.answer::<pb::ListDevicesResponse>(json!({"devices": devices, "page": page}))
}

/// CreateDevice: this app's own key, in at once; the same key again is the same device (devices.add).
pub async fn create_device(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = has(&given, "device");
    let req: pb::CreateDeviceRequest = call.parse(given)?;
    let mut found = vec![];
    if !set {
        found.push(("device".into(), "value is required".into()));
    }
    device_rules(&mut found, "device", &req.device);
    invalid(found)?;
    let d = &*req.device;
    if d.shares == Some(true) {
        return Err(ApiError::new(
            422,
            "invalid_request",
            "device.shares: a new device keeps its own panes; share them with UpdateDevice once it's in",
        ));
    }
    let kind = match d.kind.to_i32() {
        1 => Some("mobile"),
        2 => Some("desktop"),
        3 => {
            let why = "device.kind: a machine's own key is its node's to register";
            return Err(ApiError::new(422, "invalid_request", why));
        }
        _ => None,
    };
    if d.label.is_empty() {
        // models.py NewDevice, as pydantic words it (typed/you.py `v1`)
        return Err(ApiError::new(422, "invalid_request", "name: String should have at least 1 character"));
    }
    a_device(&call).await?;
    let raw = public_key(&d.key)?;
    let (fp, name, key) = (fingerprint(&raw), words(&d.label), d.key.clone());
    let (m, t) = (call.p.member_id, call.p.token_id);
    // a new device that's in is a push to its person's devices, sent from Python's process
    if pushes(&call.db, m, t, &fp, kind).await? {
        return Err(ApiError::to_python("a new device, whose arrival is a push"));
    }
    let p = call.p.clone();
    let tx = call.write().await?;
    let sql = format!("SELECT {COLS} FROM devices WHERE member_id = $1 AND fingerprint = $2");
    let (d, new) = match tx.query_opt(&sql, &[&m, &fp]).await? {
        Some(r) => {
            let mut row = dev(&r);
            if row.kind == "machine" {
                let why = format!("key: {}'s own key, a machine's, not an app's", row.name);
                return Err(ApiError::new(409, "conflict", why));
            }
            if row.token_id != Some(t) || kind.is_some_and(|k| k != row.kind) {
                let sql = format!(
                    "UPDATE devices SET token_id = $1, kind = COALESCE($2, kind), left_at = CASE WHEN token_id IS \
                     DISTINCT FROM $1 THEN NULL ELSE left_at END WHERE id = $3 RETURNING {COLS}"
                );
                row = dev(&tx.query_one(&sql, &[&t, &kind, &row.id]).await?);
            }
            (row, false)
        }
        None => {
            let Some(kind) = kind else {
                let why = "kind: a new device says whether it's mobile (iOS, iPadOS) or desktop (the Mac)";
                return Err(ApiError::bad(why));
            };
            let count: i64 = tx.query_one("SELECT COUNT(*) FROM devices WHERE member_id = $1", &[&m]).await?.get(0);
            if count >= MAX_DEVICES {
                return Err(ApiError::new(409, "conflict", format!("at most {MAX_DEVICES} devices: remove one first")));
            }
            if pushes(&tx, m, t, &fp, Some(kind)).await? {
                // (it changed since it was read: once more, and Python's core answers it)
                return Err(ApiError::new(409, "conflict", "your devices changed as it registered: send it again"));
            }
            let removed = tx
                .query_opt(
                    "DELETE FROM device_removals WHERE member_id = $1 AND fingerprint = $2 RETURNING token_id",
                    &[&m, &fp],
                )
                .await?;
            let left_at = removed.filter(|r| r.get::<_, i64>(0) == t).map(|_| now());
            let sql = format!(
                "INSERT INTO devices (member_id, token_id, name, public_key, fingerprint, created_at, kind, left_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {COLS}"
            );
            let row = tx.query_one(&sql, &[&m, &t, &name, &key, &fp, &now(), &kind, &left_at]).await?;
            let d = dev(&row);
            let detail = json!({"name": d.name, "fingerprint": d.fp});
            audit(&tx, &p, first_workspace_tx(&tx, m).await?, "device.added", &format!("dev_{}", d.id), Some(detail))
                .await?;
            (d, true)
        }
    };
    tx.commit().await?;
    let s = seen(&call).await?;
    call.answer::<pb::CreateDeviceResponse>(json!({"device": device_out(&call, &d, &s), "existed": !new}))
}

/// The caller's first workspace, where audit.by puts a row with none named (audit.workspace_of).
async fn first_workspace_tx(tx: &crate::Tx<'_>, m: i64) -> Result<i64, ApiError> {
    let sql = "SELECT workspace_id FROM workspace_members WHERE member_id = $1 ORDER BY workspace_id LIMIT 1";
    Ok(tx.query_opt(sql, &[&m]).await?.map_or(1, |r| r.get(0)))
}

/// Whether registering this key would make a new device that's in, from a sign-in with no device yet: the push
/// terminals.py `add_device` sends ("<name> is in"). Not one that would be refused, nor a key this sign-in replaces,
/// nor one forgotten on this sign-in (it comes back out).
async fn pushes(
    db: &crate::Timed<impl GenericClient>,
    m: i64,
    t: i64,
    fp: &str,
    kind: Option<&str>,
) -> Result<bool, ApiError> {
    let row = db
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM devices WHERE member_id = $1 AND fingerprint = $3), \
                    (SELECT COUNT(*) FROM devices WHERE member_id = $1), \
                    EXISTS (SELECT 1 FROM devices WHERE member_id = $1 AND token_id = $2), \
                    EXISTS (SELECT 1 FROM device_removals WHERE member_id = $1 AND fingerprint = $3 AND token_id = $2)",
            &[&m, &t, &fp],
        )
        .await?;
    let (exists, count, replacing, removed): (bool, i64, bool, bool) = (row.get(0), row.get(1), row.get(2), row.get(3));
    Ok(!exists && kind.is_some() && count < MAX_DEVICES && !replacing && !removed)
}

/// UpdateDevice: whether a device shares its panes (panes.py `share`).
pub async fn update_device(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = has(&given, "device");
    let req: pb::UpdateDeviceRequest = call.parse(given)?;
    let mut found = vec![];
    device_ref_rules(&mut found, "device", set, &req.device);
    device_rules(&mut found, "changes", &req.changes);
    invalid(found)?;
    let id = device_id(&call, &req.device).await?;
    let c = &*req.changes;
    let paths: HashSet<String> = if !req.update_mask.paths.is_empty() {
        req.update_mask.paths.iter().cloned().collect()
    } else {
        let given = [
            ("id", !c.id.is_empty()),
            ("label", !c.label.is_empty()),
            ("kind", c.kind.to_i32() != 0),
            ("fingerprint", !c.fingerprint.is_empty()),
            ("state", c.state.to_i32() != 0),
            ("approved_by", c.approved_by.is_some()),
            ("created_at", c.created_at.is_set()),
            ("key", !c.key.is_empty()),
            ("current", c.current),
            ("name", !c.name.is_empty()),
            ("shares", c.shares.is_some()),
            ("roots_on", !c.roots_on.is_empty()),
            ("app", c.app.is_set()),
        ];
        given.iter().filter(|(_, set)| *set).map(|(f, _)| f.to_string()).collect()
    };
    let mut other: Vec<&String> = paths.iter().filter(|p| *p != "shares").collect();
    if !other.is_empty() {
        other.sort();
        let other: Vec<&str> = other.iter().map(|s| s.as_str()).collect();
        let why = format!("changes: only whether it shares its panes changes, not {}", other.join(", "));
        return Err(ApiError::new(422, "invalid_request", why));
    }
    if !paths.is_empty() {
        let n = decode("dev", "device", &id)?;
        let on = c.shares.unwrap_or(false);
        let (p, m) = (call.p.clone(), call.p.member_id);
        let tx = call.write().await?;
        let (name, changed) = share(&tx, m, n, on).await?.ok_or_else(|| not_found("device"))?;
        if changed {
            let detail = json!({"name": name, "shares": on});
            audit(&tx, &p, first_workspace_tx(&tx, m).await?, "device.share_panes", &id, Some(detail)).await?;
        }
        tx.commit().await?;
    }
    let sql = format!("SELECT {COLS} FROM devices WHERE member_id = $1 AND id = $2");
    let n = decode("dev", "device", &id).unwrap_or(0);
    let Some(row) = call.db.query_opt(&sql, &[&call.p.member_id, &n]).await? else {
        return Err(ApiError::new(404, "not_found", "device not found"));
    };
    let s = seen(&call).await?;
    call.answer::<pb::UpdateDeviceResponse>(json!({"device": device_out(&call, &dev(&row), &s)}))
}

/// panes.py `share`: one of this person's devices starts or stops sharing its panes, in each workspace. On, it moves
/// onto the shared layout (its own becomes it when there's none); off, it gets a copy of the shared one. (Its name and
/// whether it changed; None when it isn't theirs.)
async fn share(tx: &crate::Tx<'_>, m: i64, device: i64, on: bool) -> Result<Option<(String, bool)>, ApiError> {
    let d = tx
        .query_opt("SELECT name, share_panes FROM devices WHERE id = $1 AND member_id = $2 FOR UPDATE", &[&device, &m])
        .await?;
    let Some(d) = d else { return Ok(None) };
    let name: String = d.get(0);
    if d.get::<_, bool>(1) == on {
        return Ok(Some((name, false)));
    }
    // each workspace's own layout of the device's ("mine") and the shared one
    type Layout = (i64, String, Option<i64>);
    let mut spaces: Vec<(i64, Option<Layout>, Option<Layout>)> = vec![];
    let rows = tx
        .query(
            "SELECT workspace_id, device_id, version, layout, updated_by FROM layouts WHERE member_id = $1 \
             AND (device_id = $2 OR device_id IS NULL) FOR UPDATE",
            &[&m, &device],
        )
        .await?;
    for r in rows {
        let ws: i64 = r.get(0);
        let at = match spaces.iter().position(|s| s.0 == ws) {
            Some(i) => i,
            None => {
                spaces.push((ws, None, None));
                spaces.len() - 1
            }
        };
        let layout = Some((r.get(2), r.get(3), r.get(4)));
        if r.get::<_, Option<i64>>(1).is_some() {
            spaces[at].1 = layout;
        } else {
            spaces[at].2 = layout;
        }
    }
    let t = now();
    for (ws, mine, shared) in spaces {
        if mine.is_some() && (!on || shared.is_some()) {
            tx.execute(
                "DELETE FROM layouts WHERE member_id = $1 AND workspace_id = $2 AND device_id = $3",
                &[&m, &ws, &device],
            )
            .await?;
        }
        if on && shared.is_none() {
            tx.execute(
                "UPDATE layouts SET device_id = NULL, unclaimed = false WHERE member_id = $1 AND workspace_id = $2 \
                 AND device_id = $3",
                &[&m, &ws, &device],
            )
            .await?;
        } else if on {
            let version = mine.map_or(0, |l| l.0 + 1);
            tx.execute(
                "UPDATE layouts SET version = GREATEST(version, $1), unclaimed = false WHERE member_id = $2 \
                 AND workspace_id = $3 AND device_id IS NULL",
                &[&version, &m, &ws],
            )
            .await?;
        } else if let Some((version, layout, by)) = shared {
            tx.execute(
                "INSERT INTO layouts (member_id, workspace_id, device_id, version, layout, updated_at, updated_by) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[&m, &ws, &device, &version, &layout, &t, &by],
            )
            .await?;
        }
    }
    tx.execute("UPDATE devices SET share_panes = $1 WHERE id = $2", &[&on, &device]).await?;
    Ok(Some((name, true)))
}

/// DeleteDevice: forget one of your devices' keys (devices.py `forget`): its sign-in is remembered, so its app
/// registers it again out.
pub async fn delete_device(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = has(&given, "device");
    let req: pb::DeleteDeviceRequest = call.parse(given)?;
    let mut found = vec![];
    device_ref_rules(&mut found, "device", set, &req.device);
    invalid(found)?;
    let id = device_id(&call, &req.device).await?;
    a_device(&call).await?;
    let p = call.p.clone();
    let tx = call.write().await?;
    let n = decode("dev", "device", &id)?;
    let row = tx
        .query_opt(
            "DELETE FROM devices WHERE id = $1 AND member_id = $2 RETURNING name, fingerprint, token_id",
            &[&n, &p.member_id],
        )
        .await?;
    let Some(row) = row else { return Err(not_found("device")) };
    let (name, fp, token): (String, String, Option<i64>) = (row.get(0), row.get(1), row.get(2));
    tx.execute(
        "INSERT INTO device_removals (member_id, fingerprint, token_id, removed_at) \
         SELECT $1, $2, id, $3 FROM tokens WHERE id = $4 \
         ON CONFLICT (member_id, fingerprint) DO UPDATE SET token_id = excluded.token_id, removed_at = excluded.removed_at",
        &[&p.member_id, &fp, &now(), &token],
    )
    .await?;
    let ws = first_workspace_tx(&tx, p.member_id).await?;
    audit(&tx, &p, ws, "device.removed", &id, Some(json!({"name": name, "fingerprint": fp}))).await?;
    tx.commit().await?;
    call.answer::<pb::DeleteDeviceResponse>(json!({}))
}

/// A join's or leave's request, checked as far as Python checks it before its transaction: the caller's device app,
/// their device, and the workspace its payload names, which they own. (The device, its payload, the workspace.)
async fn signed_for(
    call: &Call,
    id: &str,
    s: &pb::Signed,
) -> Result<(Dev, serde_json::Map<String, Value>, String, i64), ApiError> {
    a_device(call).await?;
    let target = own_device(call, id).await?;
    // devices.py `payload_ws`; a payload serde reads otherwise than json.loads (NaN, a lone surrogate) is Python's
    let data = match serde_json::from_str::<Value>(&s.payload) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return Err(ApiError::bad("signed.payload: ws, the workspace it's for")),
        Err(_) => return Err(ApiError::to_python("a signed payload this core can't read")),
    };
    let Some(ws) = data.get("ws").and_then(Value::as_str).map(str::to_string) else {
        return Err(ApiError::bad("signed.payload: ws, the workspace it's for"));
    };
    // terminals.py `owner_of`
    let wid = decode("ws", "workspace", &ws)?;
    let role = call
        .db
        .query_opt(
            "SELECT role FROM workspace_members WHERE workspace_id = $1 AND member_id = $2",
            &[&wid, &call.p.member_id],
        )
        .await?;
    if role.is_none_or(|r| r.get::<_, String>(0) != "owner") {
        return Err(ApiError::forbidden("only the workspace's owners let devices in, or take them out"));
    }
    Ok((target, data, ws, wid))
}

/// devices.py `signed_in` over `check`: signed by one of this person's devices that's in, saying exactly what's asked
/// (`expected`, then ws), within a minute of now, with a nonce. Its signer's fingerprint.
async fn signed_in(
    tx: &crate::Tx<'_>,
    m: i64,
    s: &pb::Signed,
    data: &serde_json::Map<String, Value>,
    expected: &[(&str, &str)],
    roots: &HashMap<String, Vec<String>>,
    wid: i64,
) -> Result<String, ApiError> {
    let signer = s.device.to_uppercase();
    let row = tx
        .query_opt("SELECT public_key FROM devices WHERE member_id = $1 AND fingerprint = $2", &[&m, &signer])
        .await?;
    let Some(row) = row else {
        return Err(ApiError::bad("signed.device: not one of your devices (POST /v1/me/devices registers it)"));
    };
    let sig = B64.decode(&s.signature).unwrap_or_default();
    if sig.len() != 64 {
        return Err(ApiError::bad("signed.signature: base64 of the raw r‖s, 64 bytes"));
    }
    let key = B64.decode(row.get::<_, &str>(0)).ok().and_then(|k| VerifyingKey::from_sec1_bytes(&k).ok());
    let sig = Signature::from_slice(&sig).ok().map(|s| s.normalize_s().unwrap_or(s)); // either S, as cryptography takes
    let ok =
        matches!((key, sig), (Some(k), Some(g)) if k.verify(format!("{PREFIX}{}", s.payload).as_bytes(), &g).is_ok());
    if !ok {
        return Err(ApiError::bad("signed.signature: doesn't verify against that device's key"));
    }
    for (k, v) in expected {
        if data.get(*k).and_then(Value::as_str) != Some(*v) {
            return Err(ApiError::bad(format!(
                "signed.payload: {k} isn't what's asked ({})",
                py::dumps(&json!(v), false)
            )));
        }
    }
    let fresh = data.get("ts").and_then(Value::as_i64).is_some_and(|ts| (now() - ts as f64).abs() <= CLOCK_SECONDS);
    if !fresh {
        return Err(ApiError::bad(format!("signed.payload: ts, in unix seconds, within {CLOCK_SECONDS} s of now")));
    }
    let nonce = data.get("nonce").and_then(Value::as_str);
    if !nonce.is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
        return Err(ApiError::bad("signed.payload: nonce, 32 hex characters"));
    }
    // devices.py `is_in`
    let is_in = roots.contains_key(&signer)
        || tx
            .query_opt(
                "SELECT 1 FROM devices d JOIN workspace_members wm ON wm.member_id = d.member_id WHERE d.member_id = $1 \
                 AND d.fingerprint = $2 AND d.left_at IS NULL AND wm.workspace_id = $3",
                &[&m, &signer, &wid],
            )
            .await?
            .is_some();
    if !is_in {
        return Err(ApiError::forbidden(format!(
            "signed.device: {signer} isn't in: let it in from one of your devices that is, or pin it on a machine \
             (`pointman init`)"
        )));
    }
    Ok(signer)
}

/// devices.py `once`: a join's or leave's nonce, taken once.
async fn once(tx: &crate::Tx<'_>, nonce: &str) -> Result<(), ApiError> {
    tx.execute("DELETE FROM device_nonces WHERE at < $1", &[&(now() - NONCE_SECONDS)]).await?;
    let took = tx
        .query_opt(
            "INSERT INTO device_nonces (nonce, at) VALUES ($1, $2) ON CONFLICT DO NOTHING RETURNING nonce",
            &[&nonce, &now()],
        )
        .await?;
    if took.is_none() {
        return Err(ApiError::bad("signed.payload: nonce: that one's been used (sign it again)"));
    }
    Ok(())
}

/// JoinDevice: let one of your devices with no join yet in, signed by another that's in (devices.py `join`).
pub async fn join_device(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let (set, signed) = (has(&given, "device"), has(&given, "signed"));
    let req: pb::JoinDeviceRequest = call.parse(given)?;
    let mut found = vec![];
    device_ref_rules(&mut found, "device", set, &req.device);
    signed_rules(&mut found, signed, &req.signed);
    invalid(found)?;
    let id = device_id(&call, &req.device).await?;
    let s = &*req.signed;
    let (target, data, ws, wid) = signed_for(&call, &id, s).await?;
    // a key replaced on the same sign-in (devices.replace) carries its layouts over: Python's
    let signer = s.device.to_uppercase();
    if target.token_id.is_some() && data.get("replaces").and_then(Value::as_str) == Some(signer.as_str()) {
        let old = call
            .db
            .query_opt(
                "SELECT token_id FROM devices WHERE member_id = $1 AND fingerprint = $2",
                &[&call.p.member_id, &signer],
            )
            .await?;
        if old.is_some_and(|r| r.get::<_, Option<i64>>(0) == target.token_id) {
            return Err(ApiError::to_python("a join that replaces a key"));
        }
    }
    let p = call.p.clone();
    let tx = call.write().await?;
    let joined = || ApiError::new(409, "conflict", format!("{} has joined already", target.name));
    if target.join_signed.is_some() {
        return Err(joined());
    }
    let roots = roots(&tx, &[wid]).await?;
    let expected =
        [("op", "device.join"), ("device", target.fp.as_str()), ("key", target.key.as_str()), ("ws", ws.as_str())];
    let signer = signed_in(&tx, p.member_id, s, &data, &expected, &roots, wid).await?;
    if signer == target.fp {
        return Err(ApiError::forbidden("signed.device: another of your devices lets it in, not itself"));
    }
    if !data.get("name").is_some_and(Value::is_string) {
        return Err(ApiError::bad("signed.payload: name, the device's name as you saw it"));
    }
    once(&tx, data.get("nonce").and_then(Value::as_str).unwrap_or_default()).await?;
    let kept = py::dumps(&json!({"device": s.device, "payload": s.payload, "signature": s.signature}), true);
    let row = tx
        .query_opt(
            "UPDATE devices SET join_signed = $1, approved_by = $2, joined_at = $3, left_at = NULL \
             WHERE id = $4 AND join_signed IS NULL RETURNING id",
            &[&kept, &signer, &now(), &target.id],
        )
        .await?;
    if row.is_none() {
        return Err(joined()); // (another join, just now)
    }
    let detail = json!({"name": target.name, "fingerprint": target.fp, "by": signer});
    audit(&tx, &p, wid, "device.joined", &format!("dev_{}", target.id), Some(detail)).await?;
    tx.commit().await?;
    answer_device::<pb::JoinDeviceResponse>(&call, &id).await
}

/// LeaveDevice: take one of your devices out everywhere, signed by any of yours that's in (devices.py `leave`).
pub async fn leave_device(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let (set, signed) = (has(&given, "device"), has(&given, "signed"));
    let req: pb::LeaveDeviceRequest = call.parse(given)?;
    let mut found = vec![];
    device_ref_rules(&mut found, "device", set, &req.device);
    signed_rules(&mut found, signed, &req.signed);
    invalid(found)?;
    let id = device_id(&call, &req.device).await?;
    let s = &*req.signed;
    let (target, data, ws, wid) = signed_for(&call, &id, s).await?;
    let p = call.p.clone();
    let tx = call.write().await?;
    let roots = roots(&tx, &[wid]).await?;
    if target.left_at.is_some() {
        let why = match roots.get(&target.fp) {
            Some(on) => format!(
                "{} is pinned on {}, and only `pointman devices remove {}` there unpins it",
                target.name,
                on.join(", "),
                target.fp
            ),
            None => format!("{} isn't in", target.name),
        };
        return Err(ApiError::new(409, "conflict", why));
    }
    let expected = [("op", "device.leave"), ("device", target.fp.as_str()), ("ws", ws.as_str())];
    let signer = signed_in(&tx, p.member_id, s, &data, &expected, &roots, wid).await?;
    once(&tx, data.get("nonce").and_then(Value::as_str).unwrap_or_default()).await?;
    tx.execute(
        "UPDATE devices SET join_signed = NULL, approved_by = NULL, joined_at = NULL, left_at = $1 WHERE id = $2",
        &[&now(), &target.id],
    )
    .await?;
    let detail = json!({"name": target.name, "fingerprint": target.fp, "by": signer, "left": [target.fp]});
    audit(&tx, &p, wid, "device.left", &id, Some(detail)).await?;
    tx.commit().await?;
    answer_device::<pb::LeaveDeviceResponse>(&call, &id).await
}

/// `{"device": …}` as it is now, for a join's or leave's answer.
async fn answer_device<T: serde::Serialize + serde::de::DeserializeOwned>(
    call: &Call,
    id: &str,
) -> Result<Value, ApiError> {
    let d = own_device(call, id).await?;
    let s = seen(call).await?;
    call.answer::<T>(json!({"device": device_out(call, &d, &s)}))
}

// ---------------------------------------------------------------- AppService

/// ListApps: the apps signed in as you, most recently used first (people.py `list_apps`).
pub async fn list_apps(call: Call, given: Value) -> Result<Value, ApiError> {
    let req: pb::ListAppsRequest = call.parse(given)?;
    let rows = call
        .db
        .query(
            "SELECT id, name, created_at, last_used, paired_at FROM tokens WHERE member_id = $1 AND kind = 'app' \
             ORDER BY COALESCE(last_used, created_at) DESC",
            &[&call.p.member_id],
        )
        .await?;
    let (rows, page) = workspaces::paged(rows, &req.page, 100, 500)?;
    let apps: Vec<Value> = rows
        .iter()
        .map(|r| {
            let id: i64 = r.get(0);
            let mut a = json!({"id": format!("app_{id}"), "name": r.get::<_, String>(1),
                               "createdAt": stamp(r.get(2)), "current": id == call.p.token_id,
                               "device": r.get::<_, Option<f64>>(4).is_some()});
            if let Some(t) = r.get::<_, Option<f64>>(3) {
                a["lastUsedAt"] = stamp(t).into();
            }
            a
        })
        .collect();
    call.answer::<pb::ListAppsResponse>(json!({"apps": apps, "page": page}))
}

/// DeleteApp: sign an app out, the one you're using too (people.py `sign_out_app`). One with terminals open is
/// Python's: they close in its process.
pub async fn delete_app(mut call: Call, given: Value) -> Result<Value, ApiError> {
    let set = has(&given, "app");
    let req: pb::DeleteAppRequest = call.parse(given)?;
    let mut found = vec![];
    if !set {
        found.push(("app".into(), "value is required".into()));
    } else {
        pattern(&mut found, "app.id", &req.app.id, &APP_ID);
    }
    invalid(found)?;
    let n = decode("app", "app", &req.app.id)?;
    let row = call
        .db
        .query_opt(
            "SELECT id, name FROM tokens WHERE id = $1 AND member_id = $2 AND kind = 'app'",
            &[&n, &call.p.member_id],
        )
        .await?;
    let Some(row) = row else { return Err(not_found("app")) };
    let name: String = row.get(1);
    let open =
        call.db.query_opt("SELECT 1 FROM terminals WHERE token_id = $1 AND closed_at IS NULL LIMIT 1", &[&n]).await?;
    if open.is_some() {
        return Err(ApiError::to_python("an app with terminals open"));
    }
    let p = call.p.clone();
    let tx = call.write().await?;
    tx.execute("DELETE FROM tokens WHERE id = $1", &[&n]).await?;
    let ws = first_workspace_tx(&tx, p.member_id).await?;
    audit(&tx, &p, ws, "app.sign_out", &format!("app_{n}"), Some(json!({"name": name}))).await?;
    tx.commit().await?;
    call.answer::<pb::DeleteAppResponse>(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_and_keys_as_devices_py_does() {
        // a key's bytes: 04, then the P-256 generator's X and Y
        let g = hex::decode(
            "046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
        )
        .unwrap();
        let key = base64::engine::general_purpose::STANDARD.encode(&g);
        assert_eq!(public_key(&key).unwrap(), g);
        assert_eq!(fingerprint(&g), {
            let h = hex::encode_upper(Sha256::digest(&g));
            format!("{}-{}-{}-{}", &h[0..4], &h[4..8], &h[8..12], &h[12..16])
        });
        for bad in ["", "AAAA", &base64::engine::general_purpose::STANDARD.encode([4u8; 65]), &key[..key.len() - 1]] {
            assert_eq!(public_key(bad).unwrap_err().status, 400, "{bad}");
        }
    }

    #[test]
    fn joins_words_as_python_splits_them() {
        assert_eq!(words("  James's \t iPhone\u{1f}2 "), "James's iPhone 2");
        assert_eq!(words("   "), "");
    }

    #[test]
    fn a_device_ref_breaks_its_rules_as_protovalidate_words_them() {
        // tests run protovalidate itself on the same requests (typed/routes.py `violations`)
        let mut found = vec![];
        let r = pb::DeviceRef { id: "dev_0".into(), name: "dev_1".into(), ..Default::default() };
        device_ref_rules(&mut found, "device", true, &r);
        let said: Vec<&str> = found.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(said, ["device.id", "device.name", "device.name"]);
        assert_eq!(found[1].1, "a name is never shaped like an id");
        let mut found = vec![];
        device_ref_rules(&mut found, "device", true, &Default::default());
        assert_eq!(found, [("device".to_string(), "give its id or its name".to_string())]);
    }
}
