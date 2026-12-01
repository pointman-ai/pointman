//! Whoever's token it is, as Python's core reads it (server/v1/common.py `caller`, app.py `principal_for_token`): the
//! tokens table by the token's sha256, the same rate limits (per process, as Python's are: MB-1018 shares them), and
//! the same refusals in the same words.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use axum::http::{HeaderMap, Method};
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

/// The caller of a request, with the rate-limit headers to answer with; refused as Python refuses it.
pub async fn caller(
    db: &deadpool_postgres::Object,
    buckets: &Buckets,
    method: &Method,
    headers: &HeaderMap,
    address: &str,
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
            "SELECT t.id, t.name, t.role, t.last_used, t.member_id, t.kind, m.handle, m.kind \
             FROM tokens t JOIN members m ON m.id = t.member_id WHERE t.token_hash = $1",
            &[&hash_token(token)],
        )
        .await?;
    let Some(row) = row else {
        buckets.limited(format!("unauthenticated {address}"), FAILED_AUTH, "requests with unknown tokens")?;
        return Err(ApiError::new(401, "unauthenticated", "that token isn't recognised (revoked?)"));
    };
    let p = Principal {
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
    let limit = limits(p.token_kind.as_deref());
    let left = buckets.limited(format!("token {}", p.token_id), limit, "requests")?;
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
