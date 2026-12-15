//! Pairing with a board on your Wi-Fi, for an app (Next) and for `pointman join` alike: [`claim`] its code over the
//! pinned key ([`crate::pin`]), then [`poll`] until its machine allows the claim (someone typed the 4 digits) or doesn't.
//! Once allowed, the claim's secret is the token: core keeps only its hash. Blocking: run them off a UI thread.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::pin::{self, Pinned};
use crate::Error;

/// What a claim says about who's asking. Fields left None aren't sent.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ClaimBody {
    pub code: String,
    pub name: String,
    /// a device's P-256 public key, X9.63 base64
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_key: Option<String>,
    /// "mobile" or "desktop"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_kind: Option<String>,
    /// a machine's signing key (`pointman join`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine_key: Option<String>,
    /// a machine's vault key, X25519 raw base64 (`pointman join`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault_key: Option<String>,
    /// a machine joining again: replace your machine of this name once its number is typed at the board's machine
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replace: bool,
}

/// A claim waiting for its machine's Allow.
#[derive(Clone, Debug)]
pub struct Claim {
    pub claim: String,
    /// the token, once it's allowed
    pub secret: String,
    /// the 4 digits to type on the machine
    pub r#match: String,
    pub expires_at: String,
    /// it replaces your machine of that name once allowed (`replace`)
    pub replaces: bool,
    /// and comes with another vault key, so secrets shared with that machine stop opening there until shared again
    pub secrets_stop: bool,
    url: String,
    agent: ureq::Agent,
    pinned: Arc<Pinned>,
}

/// What the machine has said about a claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Pending,
    Allowed { token: String, handle: String },
    /// refused at the machine, with why (a wrong number, a second claim)
    Denied(String),
    /// ran out before it was allowed, or core no longer has it
    Expired,
}

/// Whether `url`'s host is on your own network: a private, link-local or loopback IP, or a `.local` name. Only such a
/// board is trusted by its key alone, so a link can't take a public board (hosted Pointman) off the system's roots.
/// A URL with `@` or `\` in it is refused outright: parsers disagree on where its host is (`https://evil.com\@10.0.0.5`).
pub fn nearby(url: &str) -> bool {
    if url.contains(['@', '\\']) {
        return false;
    }
    let rest = url.trim().split_once("://").map_or("", |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    }
    .to_ascii_lowercase();
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        // unique local fc00::/7, link-local fe80::/10
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00 || ip.segments()[0] & 0xffc0 == 0xfe80,
        Err(_) => host.len() > ".local".len() && host.ends_with(".local"),
    }
}

/// Why a pinned client won't go to `url`: it isn't https on your network.
pub(crate) fn not_nearby(url: &str) -> Error {
    Error::Request(format!("a pinned board is https on your network (a private address or a .local name), not {url:?}"))
}

/// Claims `body.code` at the board at `url` (https on your network: [`nearby`]), trusting only the key `pin` names.
pub fn claim(url: &str, pin: &str, body: &ClaimBody) -> Result<Claim, Error> {
    let url = url.trim().trim_end_matches('/').to_string();
    if !url.starts_with("https://") || !nearby(&url) {
        return Err(not_nearby(&url));
    }
    let pinned = Pinned::new(pin);
    let config = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(30))).build();
    let agent = pin::agent(&pinned, config)?;
    let body = serde_json::to_vec(body).map_err(|e| Error::Request(e.to_string()))?;
    let sent = agent.post(format!("{url}/v1/pair/claim")).header("Content-Type", "application/json").send(&body[..]);
    let (status, v) = read(sent, &url, &pinned)?;
    if status != 201 {
        return Err(crate::http::status_error(status, &v.to_string()));
    }
    let field = |k: &str| v[k].as_str().map(str::to_string).filter(|s| !s.is_empty());
    let (Some(claim), Some(secret), Some(r#match)) = (field("claim"), field("secret"), field("match")) else {
        return Err(Error::Decode(format!("the board's claim isn't one: {v}")));
    };
    let flag = |k: &str| v[k].as_bool().unwrap_or(false);
    Ok(Claim {
        claim,
        secret,
        r#match,
        expires_at: field("expires_at").unwrap_or_default(),
        replaces: flag("replaces"),
        secrets_stop: flag("secrets_stop"),
        url,
        agent,
        pinned,
    })
}

/// Whether the machine has allowed `claim` yet. Ask again every couple of seconds while it's [`Answer::Pending`].
pub fn poll(claim: &Claim) -> Result<Answer, Error> {
    let sent = claim.agent.get(format!("{}/v1/pair/claim/{}", claim.url, claim.claim)).header("X-Claim-Secret", &claim.secret).call();
    let (status, v) = read(sent, &claim.url, &claim.pinned)?;
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    match (status, v["state"].as_str()) {
        (200, Some("pending")) => Ok(Answer::Pending),
        // the token is the claim's secret (core says it again)
        (200, Some("allowed")) => Ok(Answer::Allowed { token: claim.secret.clone(), handle: text("handle") }),
        (200, Some("denied")) => Ok(Answer::Denied(text("why"))),
        (200, Some("expired")) | (404, _) => Ok(Answer::Expired),
        _ => Err(crate::http::status_error(status, &v.to_string())),
    }
}

/// The status and JSON of an answer; another key than the pin's is [`Error::KeyChanged`].
fn read(sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>, url: &str, pinned: &Pinned) -> Result<(u16, Value), Error> {
    match sent {
        Ok(mut r) => {
            let text = r.body_mut().read_to_string().unwrap_or_default();
            Ok((r.status().as_u16(), serde_json::from_str(&text).unwrap_or(Value::String(text))))
        }
        Err(e) => Err(pinned.changed(url).unwrap_or_else(|| Error::Network(format!("can't reach {url}: {e}")))),
    }
}
