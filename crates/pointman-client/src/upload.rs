//! A file's bytes going up (VEL-84), as the Mac app sends them (API.swift's `upload`): CreateUpload {sha256, size, mime},
//! and core says how. Done already: it has those bytes. Through core: they're PUT to /v1/workspaces/{ws}/uploads/{id}
//! from `received` on, in one request up to 16 MiB and in 4 MiB pieces past that, each answering how far it's got. To
//! the bucket: each part still missing PUT to its signed URL, then CompleteUpload, which stitches them (a 409: some never
//! came). A round that didn't finish asks again, up to five rounds.
//!
//! Each request is a write the guard holds (guard.rs's `FOR_A_POST`): it goes for a post in the thread the client is
//! held to, or with every write allowed. Nothing here posts: the caller makes the file (CreateFile) and the post.

use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use ureq::http::{Method, Request};

use crate::guard::For;
use crate::{Client, Error, Inner};

/// Up to this many bytes go through core in one request (Swift's `API.throughBoard`).
pub const THROUGH_CORE: u64 = 16 * 1024 * 1024;
/// Past it, the pieces sent through core.
pub const PIECE: u64 = 4 * 1024 * 1024;
const ROUNDS: usize = 5;
/// How long CompleteUpload may take: core stitches and checks a big file's parts, which can take minutes (Swift's
/// `timeoutInterval = 600`).
pub const COMPLETE_WAIT: Duration = Duration::from_secs(600);

/// Bytes to upload, read a range at a time: a file on disk is never read whole.
pub trait Bytes: Sync {
    fn len(&self) -> u64;
    fn read(&self, range: Range<u64>) -> std::io::Result<Vec<u8>>;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Bytes for &[u8] {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
    fn read(&self, range: Range<u64>) -> std::io::Result<Vec<u8>> {
        Ok(self[range.start as usize..range.end as usize].to_vec())
    }
}

/// A file's bytes, read from disk as they go.
pub struct FileBytes {
    path: PathBuf,
    len: u64,
}

impl FileBytes {
    pub fn open(path: impl Into<PathBuf>) -> std::io::Result<FileBytes> {
        let path = path.into();
        let len = std::fs::metadata(&path)?.len();
        Ok(FileBytes { path, len })
    }
}

impl Bytes for FileBytes {
    fn len(&self) -> u64 {
        self.len
    }
    fn read(&self, range: Range<u64>) -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(&self.path)?;
        f.seek(SeekFrom::Start(range.start))?;
        let mut out = vec![0; (range.end - range.start) as usize];
        f.read_exact(&mut out)?;
        Ok(out)
    }
}

/// How an upload ended: core has the bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Uploaded {
    pub sha256: String,
    pub size: u64,
}

/// What core said of an upload (its Upload message).
#[derive(Debug, Default)]
struct Plan {
    id: String,
    done: bool,
    bucket: bool,
    received: u64,
    part_size: u64,
    parts: Vec<(u64, String)>,
}

fn plan(v: &Value) -> Plan {
    let u = &v["upload"];
    let num = |x: &Value| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    Plan {
        id: u["id"].as_str().unwrap_or("").to_string(),
        done: u["done"].as_bool().unwrap_or(false),
        bucket: u["via"].as_str() == Some("VIA_BUCKET"),
        received: num(&u["received"]),
        part_size: num(&u["partSize"]),
        parts: u["parts"]
            .as_array()
            .map(|ps| ps.iter().map(|p| (num(&p["number"]), p["url"].as_str().unwrap_or("").to_string())).collect())
            .unwrap_or_default(),
    }
}

fn stopped() -> Error {
    Error::Request("the upload was stopped".into())
}

impl Client {
    /// Uploads `bytes` (whose sha256, in hex, is `sha256`) for a post in `thread`, blocking: run it on a thread of its
    /// own. `sent` hears how many bytes core (or the bucket) has so far, as they go; `stop` set ends it between
    /// requests. Ok once core has them all (a CreateFile can use them).
    pub fn upload(
        &self,
        bytes: &dyn Bytes,
        sha256: &str,
        mime: &str,
        thread: &str,
        sent: &dyn Fn(u64),
        stop: &AtomicBool,
    ) -> Result<Uploaded, Error> {
        let inner = &*self.inner;
        let what = For::Thread(thread.to_string());
        let size = bytes.len();
        for _ in 0..ROUNDS {
            if stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let req = json!({"sha256": sha256, "size": size.to_string(), "mime": mime});
            let up = plan(&crate::http::call_for(inner, "CreateUpload", req, &what)?);
            if up.done {
                sent(size);
                return Ok(Uploaded { sha256: sha256.into(), size });
            }
            if up.id.is_empty() {
                return Err(Error::Request("core didn't start the upload".into()));
            }
            let finished = if up.bucket { to_bucket(inner, bytes, &up, &what, sent, stop)? } else { through_core(inner, bytes, &up, &what, sent, stop)? };
            if finished {
                sent(size);
                return Ok(Uploaded { sha256: sha256.into(), size });
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(Error::Request("the upload kept failing; try again on a better connection".into()))
    }
}

/// The bytes PUT to core from where it's got to. True: core has them all.
fn through_core(inner: &Inner, bytes: &dyn Bytes, up: &Plan, what: &For, sent: &dyn Fn(u64), stop: &AtomicBool) -> Result<bool, Error> {
    let size = bytes.len();
    let ws = crate::http::workspace(inner)?;
    let chunk = if size <= THROUGH_CORE { size.max(1) } else { PIECE };
    let mut offset = up.received.min(size);
    sent(offset);
    while offset < size {
        if stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let end = (offset + chunk).min(size);
        let body = bytes.read(offset..end).map_err(|e| Error::Request(format!("couldn't read the file: {e}")))?;
        let url = format!("{}/v1/workspaces/{ws}/uploads/{}?offset={offset}", inner.base, up.id);
        let at = offset;
        // a 401: the sign-in asked once for its token again and, given another, the piece sent once more with it, as
        // `send` does for a call (core turned the first away before taking any of it)
        let token = inner.auth.token();
        let (mut status, mut text) = put(inner, &url, Some(&token), body.clone(), what, &|n| sent(at + n))?;
        if status == 401 && !token.is_empty() {
            if let Some(fresh) = inner.auth.refused(&token) {
                (status, text) = put(inner, &url, Some(&fresh), body, what, &|n| sent(at + n))?;
            }
        }
        if status >= 400 {
            return Err(crate::http::status_error(status, &text));
        }
        let now: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if now["done"].as_bool() == Some(true) {
            return Ok(true);
        }
        let received = now["received"].as_u64().unwrap_or(end);
        // core that answers no further on: ask it again from the start rather than loop here
        if received <= offset {
            return Ok(false);
        }
        offset = received;
    }
    Ok(true)
}

/// The parts still missing PUT to their signed URLs, then CompleteUpload. True: core has stitched them; false: some
/// didn't go (expired, aborted) or never arrived, so ask again.
fn to_bucket(inner: &Inner, bytes: &dyn Bytes, up: &Plan, what: &For, sent: &dyn Fn(u64), stop: &AtomicBool) -> Result<bool, Error> {
    if up.part_size == 0 {
        return Ok(false);
    }
    let size = bytes.len();
    let mut done = up.received.min(size);
    sent(done);
    for (number, url) in &up.parts {
        if stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let lower = number.saturating_sub(1) * up.part_size;
        let upper = (lower + up.part_size).min(size);
        if lower >= upper || url.is_empty() {
            return Ok(false);
        }
        let body = bytes.read(lower..upper).map_err(|e| Error::Request(format!("couldn't read the file: {e}")))?;
        let at = done;
        let (status, _) = put(inner, url, None, body, what, &|n| sent(at + n))?;
        match status {
            200..=299 => done += upper - lower,
            400 | 403 | 404 => return Ok(false),
            _ => return Ok(false),
        }
    }
    match crate::http::call_timed(inner, "CompleteUpload", json!({"upload": {"id": up.id}}), what, Some(COMPLETE_WAIT)) {
        Ok(_) => Ok(true),
        Err(Error::Status { status: 409, .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Counts what's read of a body as it's sent.
struct Counted<'a> {
    body: std::io::Cursor<Vec<u8>>,
    read: u64,
    heard: &'a dyn Fn(u64),
}

impl Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.body.read(buf)?;
        self.read += n as u64;
        (self.heard)(self.read);
        Ok(n)
    }
}

/// One PUT of `body` to `url` (with the token: core's; without: a bucket's signed URL), held by the guard as
/// `UploadBytes`. Sent once: a body that went isn't sent again by itself. (status, its text).
fn put(inner: &Inner, url: &str, token: Option<&str>, body: Vec<u8>, what: &For, heard: &dyn Fn(u64)) -> Result<(u16, String), Error> {
    crate::guard::check_for(&inner.effective_writes(), "UploadBytes", &Value::Null, &inner.auth.token(), &|m, r| crate::http::call(inner, m, r), what)?;
    let agent = crate::http::agent(inner)?;
    let len = body.len();
    let mut counted = Counted { body: std::io::Cursor::new(body), read: 0, heard };
    let mut req = Request::builder()
        .method(Method::PUT)
        .uri(url)
        .header("Content-Type", "application/octet-stream")
        .header("Content-Length", len.to_string());
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let req = req.body(ureq::SendBody::from_reader(&mut counted)).map_err(|e| Error::Request(e.to_string()))?;
    // a piece of 16 MiB from far away takes longer than a call's minute: only a stall stops it
    let req = agent
        .configure_request(req)
        .timeout_global(None)
        .timeout_send_body(Some(Duration::from_secs(120)))
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .build();
    match agent.run(req) {
        Ok(mut r) => {
            let status = r.status().as_u16();
            let text = r.body_mut().with_config().limit(1 << 20).read_to_string().unwrap_or_default();
            Ok((status, text))
        }
        Err(e) => Err(Error::Network(format!("the upload didn't go: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores_upload_reads_as_its_plan() {
        let p = plan(&json!({"upload": {"id": "upl_1", "received": "5", "via": "VIA_BUCKET", "partSize": "8",
            "parts": [{"number": 1, "url": "https://b/1"}, {"number": 2, "url": "https://b/2"}]}}));
        assert_eq!((p.id.as_str(), p.done, p.bucket, p.received, p.part_size), ("upl_1", false, true, 5, 8));
        assert_eq!(p.parts, [(1, "https://b/1".to_string()), (2, "https://b/2".to_string())]);
        let p = plan(&json!({"upload": {"sha256": "ab", "done": true}}));
        assert!(p.done && p.id.is_empty() && !p.bucket);
    }

    #[test]
    fn a_files_bytes_are_read_a_range_at_a_time() {
        let path = std::env::temp_dir().join(format!("pointman-client-bytes-{}", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let f = FileBytes::open(&path).unwrap();
        assert_eq!(f.len(), 10);
        assert_eq!(f.read(3..7).unwrap(), b"3456");
        assert_eq!(Bytes::read(&&b"abcdef"[..], 1..3).unwrap(), b"bc");
        std::fs::remove_file(&path).unwrap();
    }
}
