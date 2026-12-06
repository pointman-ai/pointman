//! What only Python's core answers (a call's ApiError::to_python, before this core has written anything): the
//! request goes to Python's core as it came (its method, path, query, body and headers, the client's address in
//! X-Forwarded-For), and Python's answer comes back as Python's, `x-pointman-core: python` included. Python checks,
//! limits and logs it as its own. Python out of reach: 503, and nothing was written. No answer 30 s after the request
//! came (92 s for ListEvents, a long poll Python may hold itself, under Caddy's 95): 503, though Python may still
//! finish it, so only a request that's safe to send again goes to Python (a cancel is).

use std::time::Duration;

use tokio::time::Instant;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, Request, Uri};
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;

use crate::error::ApiError;

/// Hop-by-hop headers, which each connection has its own of.
const HOP: [&str; 5] = ["connection", "keep-alive", "transfer-encoding", "upgrade", "host"];

pub async fn pass(
    python: &str,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    address: &str,
    body: Bytes,
    begun: Instant,
) -> Response {
    // a ListEvents may wait (55 s) and gather its batch kinds (30 s) in Python, or what's left of that after Rust's own
    let most = Duration::from_secs(if uri.path().ends_with("/events") { 92 } else { 30 });
    match tokio::time::timeout_at(begun + most, send(python, method, uri, headers, address, body)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            eprintln!("to python: {e}");
            ApiError::new(503, "unavailable", "core couldn't reach Python's core").into_response()
        }
        Err(_) => {
            eprintln!("to python: no answer {} s after the request came", most.as_secs());
            ApiError::new(503, "unavailable", "Python's core didn't answer in time").into_response()
        }
    }
}

async fn send(
    python: &str,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    address: &str,
    body: Bytes,
) -> anyhow::Result<Response> {
    let base: Uri = python.parse()?;
    let authority = base.authority().ok_or_else(|| anyhow::anyhow!("MB_PYTHON_URL has no host: {python}"))?.clone();
    let stream = tokio::net::TcpStream::connect(authority.as_str()).await?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream)).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    let mut req = Request::builder().method(method.clone()).uri(path);
    for (k, v) in headers {
        if !HOP.contains(&k.as_str()) {
            req = req.header(k, v);
        }
    }
    if !headers.contains_key("x-forwarded-for") {
        req = req.header("x-forwarded-for", address);
    }
    // the client's Host, as Caddy passes it on: Python names itself by it (request.base_url: a hook's URL)
    let host = match headers.get("host") {
        Some(h) => h.clone(),
        None => HeaderValue::from_str(authority.as_str())?,
    };
    req = req.header("host", host);
    let answer = sender.send_request(req.body(http_body_util::Full::new(body))?).await?;
    let (mut parts, got) = answer.into_parts();
    for h in HOP {
        parts.headers.remove(h);
    }
    let bytes = got.collect().await?.to_bytes();
    Ok(Response::from_parts(parts, Body::from(bytes)))
}
