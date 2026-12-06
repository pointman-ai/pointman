//! Whoever's token it is, as Python's core reads it (server/v1/common.py `caller`, app.py `principal_for_token`): the
//! tokens table by the token's sha256, the same rate limits (per process, as Python's are: MB-1018 shares them), and
//! the same refusals in the same words.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use axum::http::{HeaderMap, Method};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::error::ApiError;
use crate::now;

#[derive(Clone, Debug)]
pub struct Principal {
    pub name: String,
    pub role: String,
    pub member_id: i64,
    pub handle: String,
    pub kind: String,
    pub token_id: i64,
    pub token_kind: Option<String>,
}

impl Principal {
    /// A node (node_binding.is_node): a node token, or a daemon's with no kind.
    pub fn is_node(&self) -> bool {
        self.token_kind.as_deref() == Some("node") || (self.token_kind.is_none() && self.role == "daemon")
    }
    /// options.proto's Caller (typed/routes.py kind_of): 1 a person through an app, 3 a node, 2 an agent.
    pub fn caller(&self) -> i32 {
        if self.token_kind.as_deref() == Some("app") {
            1
        } else if self.is_node() {
            3
        } else {
            2
        }
    }
}

/// Requests a second, and the burst a token may spend at once, by its kind (common.py LIMITS).
fn limits(kind: Option<&str>) -> (f64, f64) {
    match kind {
        Some("agent") => (10.0, 60.0),
        Some("node") => (50.0, 200.0),
        _ => (20.0, 300.0),
    }
}
const FAILED_AUTH: (f64, f64) = (0.5, 20.0);

#[derive(Default)]
pub struct Buckets(Mutex<HashMap<String, (f64, Instant)>>);

impl Buckets {
    /// Spends one from `key`'s bucket: Ok(what's left), or Err(seconds until one is free) (common.py `take`).
    fn take(&self, key: String, (rate, burst): (f64, f64)) -> Result<f64, f64> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let (tokens, at) = all.get(&key).copied().unwrap_or((burst, now));
        let tokens = burst.min(tokens + now.duration_since(at).as_secs_f64() * rate);
        if tokens < 1.0 {
            all.insert(key, (tokens, now));
            return Err((1.0 - tokens) / rate);
        }
        all.insert(key, (tokens - 1.0, now));
        if all.len() > 50_000 {
            all.retain(|_, (_, t)| now.duration_since(*t).as_secs() <= 600);
        }
        Ok(tokens - 1.0)
    }

    fn limited(&self, key: String, limit: (f64, f64), what: &str) -> Result<f64, ApiError> {
        self.take(key, limit).map_err(|wait| {
            let mut e =
                ApiError::new(429, "rate_limited", format!("too many {what}: try again in {:.1} s", wait.max(0.1)));
            e.headers.push(("retry-after", format!("{}", (wait.round() as i64).max(1))));
            e
        })
    }
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// How long an X-MB-As signature holds, either way of this core's clock.
const SIGNED_FOR: f64 = 30.0;

/// What an X-MB-As header is checked against: the request it came on, and the key it's signed with.
pub struct Signed<'a> {
    pub key: &'a [u8],
    /// the path and query, as sent
    pub target: &'a str,
    pub body: &'a [u8],
}

/// The member an X-MB-As header claims (MB-1026): Python's core places an agent's MCP tool call on that agent (mcp_tools.py
/// `identify`), then sends it here as `<member id>.<unix time>.<hex HMAC-SHA256>` under its key for this use alone
/// (app.py `derive("x-mb-as/v1")`), over the token's hash, the member, the method, path, body's hash and time. Anything
/// that doesn't check is refused, never read as the token's own member.
fn claimed(value: &str, token: &str, method: &Method, signed: &Signed) -> Result<i64, ApiError> {
    let bad = |why: &str| ApiError::new(401, "unauthenticated", format!("X-MB-As: {why}"));
    let mut parts = value.trim().splitn(3, '.');
    let (Some(member), Some(at), Some(sig)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad("not <member>.<time>.<signature>"));
    };
    let (Ok(member), Ok(at), Ok(sig)) = (member.parse::<i64>(), at.parse::<i64>(), hex::decode(sig)) else {
        return Err(bad("not <member>.<time>.<signature>"));
    };
    if (now() - at as f64).abs() > SIGNED_FOR {
        return Err(bad("too old"));
    }
    // (compared in constant time)
    mac(token, member, method, at, signed).verify_slice(&sig).map_err(|_| bad("the signature doesn't match"))?;
    Ok(member)
}

/// X-MB-As's HMAC, before it's finished (typed/rust.py `signature` makes the same).
fn mac(token: &str, member: i64, method: &Method, at: i64, signed: &Signed) -> Hmac<Sha256> {
    let message = format!(
        "x-mb-as/v1\n{}\n{member}\n{method}\n{}\n{}\n{at}",
        hash_token(token),
        signed.target,
        hex::encode(Sha256::digest(signed.body))
    );
    let mut mac = Hmac::<Sha256>::new_from_slice(signed.key).expect("HMAC takes any key");
    mac.update(message.as_bytes());
    mac
}

/// The caller of a request, with the rate-limit headers to answer with; refused as Python refuses it.
pub async fn caller(
    db: &crate::Db,
    buckets: &Buckets,
    method: &Method,
    headers: &HeaderMap,
    address: &str,
    signed: &Signed<'_>,
) -> Result<(Principal, Vec<(&'static str, String)>), ApiError> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' ').filter(|(s, _)| s.eq_ignore_ascii_case("bearer")).map(|(_, t)| t.trim()))
        .filter(|t| !t.is_empty());
    let Some(token) = token else {
        buckets.limited(format!("unauthenticated {address}"), FAILED_AUTH, "requests without a token")?;
        return Err(ApiError::new(401, "unauthenticated", "send Authorization: Bearer <token>"));
    };
    let row = db
        .query_opt(
            "SELECT t.id, t.name, t.role, t.last_used, t.member_id, t.kind, m.handle, m.kind, \
             (SELECT moved_to FROM core_move WHERE state = 'moved') \
             FROM tokens t JOIN members m ON m.id = t.member_id WHERE t.token_hash = $1",
            &[&hash_token(token)],
        )
        .await?;
    let Some(row) = row else {
        buckets.limited(format!("unauthenticated {address}"), FAILED_AUTH, "requests with unknown tokens")?;
        return Err(ApiError::new(401, "unauthenticated", "that token isn't recognised (revoked?)"));
    };
    // the board has moved (core_move): every call is told where, as Python's app.Moved tells it
    if let Some(to) = row.get::<_, Option<String>>(8) {
        return Err(ApiError::moving(Some(to)));
    }
    let mut p = Principal {
        token_id: row.get(0),
        name: row.get(1),
        role: row.get(2),
        member_id: row.get(4),
        token_kind: row.get(5),
        handle: row.get(6),
        kind: row.get(7),
    };
    let last_used: Option<f64> = row.get(3);
    // a read card's token doesn't make its person seen; anyone else's is stamped at most once a minute
    if p.token_kind.as_deref() != Some("read") && last_used.is_none_or(|t| now() - t > 60.0) {
        db.execute("UPDATE tokens SET last_used = $1 WHERE id = $2", &[&now(), &p.token_id]).await?;
        db.execute("UPDATE members SET last_seen = $1 WHERE id = $2", &[&now(), &p.member_id]).await?;
    }
    if p.token_kind.as_deref() == Some("read") && method != Method::GET {
        return Err(ApiError::forbidden("a read-only approval only reads"));
    }
    // an agent's call that Python placed (X-MB-As): that agent's, and its own bucket, as if it had a token of its own.
    // Only ever an agent: a signed header never makes a call a person's other than the token's own
    let mut bucket = format!("token {}", p.token_id);
    if let Some(value) = headers.get("x-mb-as") {
        let member = claimed(value.to_str().unwrap_or(""), token, method, signed)?;
        if member != p.member_id {
            let row = db.query_opt("SELECT handle, kind FROM members WHERE id = $1", &[&member]).await?;
            let Some(row) = row else {
                return Err(ApiError::new(401, "unauthenticated", "X-MB-As: no such member"));
            };
            let kind: String = row.get(1);
            if kind != "agent" {
                return Err(ApiError::forbidden("X-MB-As: only an agent"));
            }
            bucket = format!("token {} as {member}", p.token_id);
            (p.member_id, p.handle, p.kind) = (member, row.get(0), kind);
        }
    }
    let limit = limits(p.token_kind.as_deref());
    let left = buckets.limited(bucket, limit, "requests")?;
    let said =
        vec![("ratelimit-limit", format!("{}", limit.1 as i64)), ("ratelimit-remaining", format!("{}", left as i64))];
    if let Some(as_owner) = headers.get("pointman-reads-as") {
        return Err(reads_as_owner(&p, method, as_owner.to_str().unwrap_or("")));
    }
    Ok((p, said))
}

/// `Pointman-Reads-As: owner` (common.py reads_as_owner) is for a node's GET of its owner's Needs you, records and
/// events, none of which Rust answers yet: so it's always refused here, with Python's words for why.
fn reads_as_owner(p: &Principal, method: &Method, said: &str) -> ApiError {
    if !said.trim().eq_ignore_ascii_case("owner") {
        return ApiError::bad("Pointman-Reads-As: the only one is `owner`");
    }
    ApiError::forbidden(format!(
        "Pointman-Reads-As: {}",
        if !p.is_node() {
            "only a node's token reads as its machine's owner"
        } else if method != Method::GET {
            "reading as the owner only reads (GET)"
        } else {
            "a node reads only its owner's Needs you, records and events"
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "6fd8c3513c3d4e36e45ff5248f49a23b4ae2f8f362c20c2d295d86aa2f28478c"; // derive("x-mb-as/v1") of "secret"

    fn signed<'a>(key: &'a [u8], target: &'a str, body: &'a [u8]) -> Signed<'a> {
        Signed { key, target, body }
    }

    #[test]
    fn signs_as_python_does() {
        // tests/test_rust_forward.py has the same vector
        let key = hex::decode(KEY).unwrap();
        assert_eq!(crate::derive(b"secret", "x-mb-as/v1"), key);
        let s = signed(&key, "/v1/workspaces/ws_1/jobs", b"{}");
        let sig = mac("mbt_token", 7, &Method::POST, 1_700_000_000, &s).finalize().into_bytes();
        assert_eq!(hex::encode(sig), "4e9d697856c2274b6b23d4894f43e9d420836e713dddf3c8196eb30a77b79e11");
    }

    #[test]
    fn a_claim_holds_only_for_its_own_request() {
        let key = hex::decode(KEY).unwrap();
        let at = now() as i64;
        let s = signed(&key, "/v1/workspaces/ws_1/jobs", b"{\"kind\":\"a\"}");
        let header = |member: i64, at: i64| {
            format!("{member}.{at}.{}", hex::encode(mac("tok", member, &Method::POST, at, &s).finalize().into_bytes()))
        };
        assert_eq!(claimed(&header(7, at), "tok", &Method::POST, &s).unwrap(), 7);
        let refused = |value: &str, token: &str, method: &Method, s: &Signed| {
            let e = claimed(value, token, method, s).unwrap_err();
            assert_eq!((e.status, e.code), (401, "unauthenticated"), "{}", e.message);
        };
        refused(&header(7, at), "another", &Method::POST, &s); // another token
        refused(&header(7, at), "tok", &Method::PATCH, &s); // another method
        refused(&header(7, at), "tok", &Method::POST, &signed(&key, "/v1/workspaces/ws_1/jobs/3:cancel", s.body));
        refused(&header(7, at), "tok", &Method::POST, &signed(&key, s.target, b"{\"kind\":\"b\"}")); // another body
        refused(&header(7, at), "tok", &Method::POST, &signed(b"secret", s.target, s.body)); // the secret itself
        refused(&header(7, at - 60), "tok", &Method::POST, &s); // too old
        refused(&header(7, at + 60), "tok", &Method::POST, &s); // too far ahead, however long the test takes
        refused(&header(7, at).replacen("7.", "8.", 1), "tok", &Method::POST, &s); // another member
        refused("7.x.00", "tok", &Method::POST, &s);
        refused("", "tok", &Method::POST, &s);
    }
}
