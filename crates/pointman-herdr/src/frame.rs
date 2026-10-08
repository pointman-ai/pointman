//! herdr's framing: newline-delimited JSON over a Unix socket.
//!
//! A request is one line, `{"id": "...", "method": "...", "params": {...}}` (`params` is
//! required, `{}` when empty). herdr answers with one line, `{"id", "result": {"type", ...}}` or
//! `{"id", "error": {"code", "message"}}`, and closes the connection: one request per
//! connection. `events.subscribe` is the exception: its answer
//! (`{"type": "subscription_started"}`) is followed by event lines, `{"event", "data"}`, until
//! either side closes. When herdr can't read a request's id (bad JSON, unknown method) its error
//! carries `"id": ""`.

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::error::{Error, ErrorBody, Result};

/// The longest line we accept. A `pane.read` of a big scroll-back is the largest thing herdr
/// sends; 64 MiB leaves room.
pub const MAX_FRAME_LEN: usize = 64 << 20;

/// One request line, newline included.
pub fn encode_request<P: Serialize + ?Sized>(id: &str, method: &str, params: &P) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Request<'a, P: ?Sized> {
        id: &'a str,
        method: &'a str,
        params: &'a P,
    }
    let mut line = serde_json::to_vec(&Request { id, method, params })?;
    line.push(b'\n');
    Ok(line)
}

/// An event line: `{"event": "<name>", "data": {...}}`. Lifecycle events are named with
/// underscores and repeat the name as `data.type` (`pane_created`); the per-pane subscription
/// events are dotted and have no `type` (`pane.output_matched`, `pane.agent_status_changed`,
/// `pane.scroll_changed`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize, Serialize)]
pub struct EventFrame {
    pub event: String,
    #[serde(default)]
    pub data: Value,
}

/// One line from herdr, sorted by what it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// `{"id", "result"}`: a request's answer (`result.type` says which).
    Response { id: String, result: Value },
    /// `{"id", "error"}`: a request failed (or, on a subscription, `events_lost`).
    Error { id: String, error: ErrorBody },
    /// `{"event", "data"}`: a pushed event on a subscription.
    Event(EventFrame),
}

impl Frame {
    /// Sort one line. Anything that isn't an object with `result`, `error` or `event` is a
    /// protocol error.
    pub fn parse(line: &[u8]) -> Result<Frame> {
        let value: Value =
            serde_json::from_slice(line).map_err(|e| Error::Protocol(format!("not JSON ({e}): {}", preview(line))))?;
        let Value::Object(mut obj) = value else {
            return Err(Error::Protocol(format!("not an object: {}", preview(line))));
        };
        if let Some(event) = obj.get("event").and_then(Value::as_str).map(str::to_string) {
            let data = obj.remove("data").unwrap_or(Value::Null);
            return Ok(Frame::Event(EventFrame { event, data }));
        }
        let id = match obj.get("id") {
            Some(Value::String(id)) => id.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => return Err(Error::Protocol(format!("id isn't a string: {other}"))),
        };
        if let Some(result) = obj.remove("result") {
            return Ok(Frame::Response { id, result });
        }
        if let Some(error) = obj.remove("error") {
            let error: ErrorBody = serde_json::from_value(error)
                .map_err(|e| Error::Protocol(format!("bad error body ({e}): {}", preview(line))))?;
            return Ok(Frame::Error { id, error });
        }
        Err(Error::Protocol(format!("neither result, error nor event: {}", preview(line))))
    }
}

fn preview(line: &[u8]) -> String {
    let text = String::from_utf8_lossy(line);
    let mut cut: String = text.chars().take(200).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    cut
}

/// Reads lines off a socket. Cancel-safe: bytes read stay in the buffer, so `next_line` and
/// `next_frame` can sit in a `tokio::select!`.
pub struct FrameReader<R> {
    inner: R,
    buf: Vec<u8>,
    /// Where to resume looking for a newline.
    scanned: usize,
    limit: usize,
    eof: bool,
}

impl<R: AsyncRead + Unpin> FrameReader<R> {
    pub fn new(inner: R) -> Self {
        Self::with_limit(inner, MAX_FRAME_LEN)
    }

    pub fn with_limit(inner: R, limit: usize) -> Self {
        FrameReader { inner, buf: Vec::with_capacity(8192), scanned: 0, limit, eof: false }
    }

    /// The next non-empty line without its `\n` (or `\r\n`); `None` at the end of the stream. A
    /// last line without a newline is still returned (and fails to parse if it was cut short).
    pub async fn next_line(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            if let Some(pos) = self.buf[self.scanned..].iter().position(|&b| b == b'\n') {
                let end = self.scanned + pos;
                let mut line: Vec<u8> = self.buf.drain(..=end).collect();
                self.scanned = 0;
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                return Ok(Some(line));
            }
            self.scanned = self.buf.len();
            if self.buf.len() > self.limit {
                return Err(Error::FrameTooLong { limit: self.limit });
            }
            if self.eof {
                if self.buf.iter().all(u8::is_ascii_whitespace) {
                    self.buf.clear();
                    return Ok(None);
                }
                self.scanned = 0;
                return Ok(Some(std::mem::take(&mut self.buf)));
            }
            self.buf.reserve(8192);
            if self.inner.read_buf(&mut self.buf).await? == 0 {
                self.eof = true;
            }
        }
    }

    /// The next frame, sorted; `None` at the end of the stream.
    pub async fn next_frame(&mut self) -> Result<Option<Frame>> {
        match self.next_line().await? {
            Some(line) => Frame::parse(&line).map(Some),
            None => Ok(None),
        }
    }

    pub fn into_inner(self) -> R {
        self.inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_one_line_with_params() {
        let line = encode_request("mb-1", "ping", &serde_json::json!({})).unwrap();
        assert_eq!(line, b"{\"id\":\"mb-1\",\"method\":\"ping\",\"params\":{}}\n");
    }

    #[test]
    fn sorts_frames() {
        let r = Frame::parse(br#"{"id":"a","result":{"type":"ok"}}"#).unwrap();
        assert_eq!(r, Frame::Response { id: "a".into(), result: serde_json::json!({"type": "ok"}) });
        let e = Frame::parse(br#"{"id":"","error":{"code":"invalid_request","message":"bad"}}"#).unwrap();
        assert!(matches!(e, Frame::Error { ref id, ref error } if id.is_empty() && error.code == "invalid_request"));
        let ev = Frame::parse(
            br#"{"data":{"pane_id":"w1:p1","type":"pane_exited","workspace_id":"w1"},"event":"pane_exited"}"#,
        )
        .unwrap();
        assert!(matches!(ev, Frame::Event(ref f) if f.event == "pane_exited" && f.data["pane_id"] == "w1:p1"));
        for bad in [&b"nope"[..], b"[1,2]", br#"{"id":"a"}"#, br#"{"id":7,"result":{}}"#] {
            assert!(matches!(Frame::parse(bad), Err(Error::Protocol(_))), "{}", String::from_utf8_lossy(bad));
        }
    }

    #[tokio::test]
    async fn splits_lines_across_reads() {
        // Lines split at awkward places, a CRLF, a blank line, and a last line with no newline.
        let (mut tx, rx) = tokio::io::duplex(7);
        let writer = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let data = b"{\"id\":\"1\",\"result\":{\"type\":\"ok\"}}\r\n\n{\"event\":\"x\",\"data\":{}}\n{\"id\":\"2\",\"result\":{}}";
            for chunk in data.chunks(5) {
                tx.write_all(chunk).await.unwrap();
            }
        });
        let mut reader = FrameReader::new(rx);
        assert!(matches!(reader.next_frame().await.unwrap(), Some(Frame::Response { id, .. }) if id == "1"));
        assert!(matches!(reader.next_frame().await.unwrap(), Some(Frame::Event(f)) if f.event == "x"));
        assert!(matches!(reader.next_frame().await.unwrap(), Some(Frame::Response { id, .. }) if id == "2"));
        assert!(reader.next_frame().await.unwrap().is_none());
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn refuses_huge_lines() {
        let data = [b'x'; 100];
        let mut reader = FrameReader::with_limit(&data[..], 16);
        assert!(matches!(reader.next_line().await, Err(Error::FrameTooLong { limit: 16 })));
    }

    #[tokio::test]
    async fn a_cut_frame_fails_to_parse() {
        let data = br#"{"id":"1","result":{"type":"po"#;
        let mut reader = FrameReader::new(&data[..]);
        assert!(matches!(reader.next_frame().await, Err(Error::Protocol(_))));
    }
}
