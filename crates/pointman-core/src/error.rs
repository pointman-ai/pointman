//! Core's errors as Python's /v1 answers them (server/v1/common.py install_errors): `{"error": {...more, code,
//! message}}` with the status, plus any headers (a 429's Retry-After).

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub more: Map<String, Value>,
    pub headers: Vec<(&'static str, String)>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        ApiError { status, code, message: message.into(), more: Map::new(), headers: vec![] }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, "invalid_request", message)
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, "forbidden", message)
    }
    /// Not this core's to answer: Python's core answers the request instead, as it came (lib.rs `to_python`).
    /// `what`: the case, for the log line that counts them. Only before this core has written anything.
    pub fn to_python(what: &str) -> Self {
        Self::new(503, "to_python", what)
    }
}

/// A database failure is core's own fault: a 500 that says only that (the log has the rest).
impl From<tokio_postgres::Error> for ApiError {
    fn from(e: tokio_postgres::Error) -> Self {
        eprintln!("database: {e}");
        ApiError::new(500, "internal", "core couldn't read or write its database")
    }
}

impl From<deadpool_postgres::PoolError> for ApiError {
    fn from(e: deadpool_postgres::PoolError) -> Self {
        eprintln!("database pool: {e}");
        ApiError::new(503, "unavailable", "core couldn't reach its database")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = self.more;
        body.insert("code".into(), self.code.into());
        body.insert("message".into(), self.message.into());
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut r = (status, axum::Json(serde_json::json!({ "error": body }))).into_response();
        for (k, v) in self.headers {
            if let Ok(v) = HeaderValue::from_str(&v) {
                r.headers_mut().insert(HeaderName::from_static(k), v);
            }
        }
        r
    }
}
