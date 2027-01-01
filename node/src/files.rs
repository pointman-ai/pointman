//! Files: uploading to core and publishing, as the Python node does (agent/client.py's `upload`,
//! publisher.py's `upload_and_publish`). Commands' outputs and extensions' `files.publish` use it.
//!
//! An upload asks core first (`POST /v1/node/uploads` with the file's sha256), so bytes core already
//! has are never sent again. With a bucket behind core (`mode: "s3"`) the parts go straight to it,
//! PUT to their presigned URLs side by side; asking again resumes, with fresh URLs for only the
//! parts still missing. Without a bucket, chunks go to core itself and resume from core's offset. A
//! small file goes in one PUT (`/v1/node/blobs/{sha}`). Core's JSON calls go over the stream; what
//! carries raw bytes (a small file, core's chunks, a gzipped body) goes over HTTPS with the node's
//! token, since the stream carries only JSON, at most 1 MiB a frame.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::{sleep, Instant};
use tracing::{debug, info, warn};

use crate::stream::{self, CallError, Stream};

/// Parts in flight for one upload: from Bali each connection to Nuremberg tops out near 0.2 MB/s,
/// so throughput comes from parts in flight; 16 filled the line (bench/results/upload.jsonl).
pub const PARALLEL: usize = 16;
/// The part size the node asks for (core keeps it within S3's limits).
pub const PART_SIZE: u64 = 8 << 20;
/// Up to this, one PUT to core: one round trip instead of three.
pub const SMALL: u64 = 8 << 20;
/// Core's own chunks, when it has no bucket.
pub const CHUNK: u64 = 8 << 20;
/// Parts in flight to the bucket across every upload at once (Hetzner refused some past ~100
/// connections); each waits its turn instead of timing out.
pub const MAX_INFLIGHT: usize = 32;
/// Files of one publish going up side by side (a video's proxy, poster, thumbnail and waveform).
const FILES_AT_ONCE: usize = 4;
/// Rounds of parts: each after the first asks core again, for fresh URLs for what's missing.
const ROUNDS: u32 = 6;
/// Tries at one part within a round.
const PART_TRIES: u32 = 4;
/// Tries at a call to core, for a stream that's down or a 5xx.
const CALL_TRIES: u32 = 3;
/// Chunks to core in a row that may fail before the upload gives up.
const CHUNK_TRIES: u32 = 20;
/// A part or chunk of 8 MiB over a slow line: minutes, not seconds.
const PUT_TIMEOUT: Duration = Duration::from_secs(600);
const SMALL_TIMEOUT: Duration = Duration::from_secs(120);
/// A download's longest wait for its next bytes (the Python node's `timeout=600`).
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(600);
/// A JSON call over HTTPS: core stitching a big upload's parts together takes a while.
const JSON_TIMEOUT: Duration = Duration::from_secs(900);

/// How an upload goes: the module's constants, smaller in tests.
#[derive(Debug, Clone, Copy)]
struct Limits {
    parallel: usize,
    part_size: u64,
    small: u64,
    chunk: u64,
    /// The first wait before trying again; it doubles.
    retry: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { parallel: PARALLEL, part_size: PART_SIZE, small: SMALL, chunk: CHUNK, retry: Duration::from_secs(2) }
    }
}

pub struct Files {
    /// Core's JSON calls go over the node's stream; without one (the CLI's `pointman push`), over
    /// HTTPS with the token.
    stream: Option<Arc<Stream>>,
    /// The node's token, for what goes to core over HTTPS. Without it, small files and core's own
    /// chunks can't go; parts to a bucket still can.
    token: Option<String>,
    /// Core's base URL (`https://…`, no trailing slash).
    server: String,
    http: reqwest::Client,
    limits: Limits,
    /// Parts in flight to the bucket, across every upload.
    inflight: Arc<Semaphore>,
    /// Off once core has said it doesn't take small files in one PUT (an older core).
    one_shot: AtomicBool,
}

impl Files {
    pub fn new(stream: Arc<Stream>, token: Option<String>, server: String) -> Arc<Self> {
        Self::with_limits(Some(stream), token, server, Limits::default())
    }

    /// For the CLI, which has no stream: every call to core goes over HTTPS with `token`, as the
    /// Python node's client did, with agent.toml's `upload_parallel` and `upload_part_mb`.
    pub fn over_https(token: String, server: String, parallel: usize, part_size: u64) -> Arc<Self> {
        let limits = Limits { parallel: parallel.max(1), part_size, ..Limits::default() };
        Self::with_limits(None, Some(token), server, limits)
    }

    fn with_limits(stream: Option<Arc<Stream>>, token: Option<String>, server: String, limits: Limits) -> Arc<Self> {
        Arc::new(Files {
            stream,
            token: token.filter(|t| !t.is_empty()),
            server: server.trim().trim_end_matches('/').to_string(),
            http: http_client(limits.parallel),
            limits,
            inflight: Arc::new(Semaphore::new(MAX_INFLIGHT.max(limits.parallel))),
            one_shot: AtomicBool::new(true),
        })
    }

    /// Uploads one file and gives its sha256. Skips it if core already has those bytes.
    pub async fn upload(
        &self,
        path: &Path,
        mime: Option<&str>,
        progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<String> {
        let started = Instant::now();
        let name = file_name(path);
        let (sha, size) = hash_file(path).await?;
        if size <= self.limits.small
            && self.token.is_some()
            && self.one_shot.load(Ordering::Relaxed)
            && self.put_small(path, &sha, mime).await?
        {
            progress(1.0);
            debug!("uploaded {name} ({size} bytes) in one PUT in {:?}", started.elapsed());
            return Ok(sha);
        }
        let ask =
            json!({"sha256": sha, "size": size, "mime": mime, "direct": true, "part_size": self.limits.part_size});
        let start = self.core("POST", "/v1/node/uploads", Some(&ask)).await?;
        if start["exists"] == true {
            progress(1.0);
            debug!("{name}: core has it already");
            return Ok(sha);
        }
        if start["mode"] == "s3" {
            self.upload_parts(path, &ask, start, progress).await?;
        } else {
            self.upload_to_core(path, &ask, start, progress).await?;
        }
        progress(1.0);
        info!("uploaded {name} ({size} bytes) in {:.1} s", started.elapsed().as_secs_f64());
        Ok(sha)
    }

    /// A file core links to (a signed `/media/…` link, or a full URL), saved at `dest` by way of
    /// `<dest>.part`; with `sha256`, kept only if its bytes match (extensions.py's `_download`). Each
    /// read may wait up to 10 minutes, as the Python node's did; the whole may take as long as it takes.
    pub async fn download(&self, url: &str, dest: &Path, sha256: Option<&str>) -> Result<()> {
        let name = file_name(dest);
        // a signed link carries its own auth, and a full URL may be a bucket's: no token goes with either
        let full = if url.starts_with("http://") || url.starts_with("https://") {
            url.to_string()
        } else {
            format!("{}{url}", self.server)
        };
        let mut r = self
            .http
            .get(&full)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("couldn't fetch {name} from the board: {}", e.without_url()))?;
        if r.status().as_u16() != 200 {
            bail!("couldn't fetch {name} from the board ({})", r.status().as_u16());
        }
        let tmp = dest.with_file_name(format!("{name}.part"));
        // written and hashed off the async threads, as it arrives
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
        let to = tmp.clone();
        let writer = tokio::task::spawn_blocking(move || -> Result<String> {
            let mut f = std::fs::File::create(&to).with_context(|| format!("creating {}", to.display()))?;
            let mut h = Sha256::new();
            while let Some(chunk) = rx.blocking_recv() {
                h.update(&chunk);
                f.write_all(&chunk).with_context(|| format!("writing {}", to.display()))?;
            }
            f.flush()?;
            Ok(format!("{:x}", h.finalize()))
        });
        let got = loop {
            match tokio::time::timeout(DOWNLOAD_READ_TIMEOUT, r.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    if tx.send(chunk.to_vec()).await.is_err() {
                        break Ok(()); // the writer stopped: its error says why
                    }
                }
                Ok(Ok(None)) => break Ok(()),
                Ok(Err(e)) => break Err(anyhow::anyhow!("fetching {name} from the board: {}", e.without_url())),
                Err(_) => break Err(anyhow::anyhow!("fetching {name}: the board sent nothing for 10 minutes")),
            }
        };
        drop(tx);
        let written = writer.await?;
        let hash = match (got, written) {
            (Ok(()), Ok(hash)) => hash,
            (Err(e), _) | (_, Err(e)) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
        };
        if sha256.is_some_and(|want| want != hash) {
            let _ = std::fs::remove_file(&tmp);
            bail!("{name} didn't match its hash; not used");
        }
        std::fs::rename(&tmp, dest).with_context(|| format!("moving {} into place", tmp.display()))?;
        Ok(())
    }

    /// `body` is `/v1/node/publish`'s payload, except that each `files[]` entry has `file` (a path
    /// on this machine) instead of `sha256`; `path` keeps core's meaning, a file's place in a page's
    /// bundle. Each file must be inside one of `roots`, or it's refused before anything is sent.
    /// Uploads each file once, swaps in its sha256 (and `name` and `size` when they're missing),
    /// POSTs, and returns core's answer as is. An entry with a `sha256` and no `file` goes as it is.
    pub async fn publish(&self, mut body: Value, roots: &[PathBuf]) -> Result<Value> {
        let roots: Vec<PathBuf> = roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
        let entries = body.get_mut("files").and_then(Value::as_array_mut).context("a publish needs `files`, a list")?;
        // every file checked before anything is sent; the same file twice goes up once
        let mut wanted: Vec<(PathBuf, Option<String>)> = Vec::new();
        let mut which: Vec<Option<(usize, PathBuf)>> = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            let entry = entry.as_object().with_context(|| format!("files[{i}] isn't an object"))?;
            match entry.get("file") {
                None | Some(Value::Null) => {
                    if !entry.get("sha256").is_some_and(Value::is_string) {
                        bail!("files[{i}] needs `file`, a path on this machine (or the `sha256` of one core has)");
                    }
                    which.push(None);
                }
                Some(Value::String(given)) => {
                    let given = PathBuf::from(given);
                    let real = inside(&given, &roots).with_context(|| format!("files[{i}]"))?;
                    let n = match wanted.iter().position(|(w, _)| *w == real) {
                        Some(n) => n,
                        None => {
                            let mime = entry.get("mime").and_then(Value::as_str).map(str::to_string);
                            wanted.push((real, mime));
                            wanted.len() - 1
                        }
                    };
                    which.push(Some((n, given)));
                }
                Some(_) => bail!("files[{i}].file must be a path"),
            }
        }
        let quiet = |_: f64| {};
        let quiet = &quiet;
        // owned paths in each future, so the whole publish is Send (the host boxes it)
        let shas: Vec<String> = futures_util::stream::iter(wanted.clone())
            .map(|(path, mime)| async move { self.upload(&path, mime.as_deref(), quiet).await })
            .buffered(FILES_AT_ONCE)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_>>()?;
        for (entry, which) in entries.iter_mut().zip(which) {
            let (Some((n, given)), Some(entry)) = (which, entry.as_object_mut()) else { continue };
            entry.remove("file");
            entry.insert("sha256".into(), shas[n].clone().into());
            if entry.get("name").is_none_or(Value::is_null) {
                entry.insert("name".into(), file_name(&given).into());
            }
            if entry.get("size").is_none_or(Value::is_null) {
                let size = std::fs::metadata(&wanted[n].0).map(|m| m.len()).unwrap_or(0);
                entry.insert("size".into(), size.into());
            }
        }
        self.core("POST", "/v1/node/publish", Some(&body)).await
    }

    /// PUTs `body` to core gzipped (`Content-Type: application/gzip`) over HTTPS with the node's
    /// token, for the routes that take only gzip (the Files tab's index, `PUT /v1/node/agent/index`):
    /// the stream carries only JSON. Gives core's status and its JSON body (Null when there's none),
    /// whatever the status; an Err only when core couldn't be asked.
    pub async fn put_gzip(&self, path: &str, body: &Value) -> Result<(u16, Value)> {
        if !path.starts_with("/v1/") || path.split(['/', '?']).any(|s| s == "..") {
            bail!("{path:?} isn't a path of core's API (/v1/…)");
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&serde_json::to_vec(body)?)?;
        let r = self
            .to_core(Method::PUT, path)?
            .header(reqwest::header::CONTENT_TYPE, "application/gzip")
            .body(gz.finish()?)
            .timeout(SMALL_TIMEOUT)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("PUT {path}: {}", e.without_url()))?;
        let status = r.status().as_u16();
        Ok((status, json_of(&r.bytes().await.unwrap_or_default())))
    }

    /// Uploads one file into a workspace's own bytes, through /v1's uploads (UploadService: CreateUpload, its bytes,
    /// then CompleteUpload unless it's done), and gives its sha256: what a run's log goes up as (MB-669), since only
    /// these grant the workspace the bytes (the node's own /v1/node/uploads store them for no workspace). Bytes the
    /// workspace has already go nowhere.
    pub async fn upload_to_workspace(&self, ws: &str, path: &Path, mime: Option<&str>) -> Result<String> {
        let name = file_name(path);
        let (sha, size) = hash_file(path).await?;
        let base = format!("/v1/workspaces/{ws}/uploads");
        let ask = json!({"workspace": {"id": ws}, "sha256": sha, "size": size, "mime": mime});
        // an Upload as /v1 gives it: on its own, or in a CreateUploadResponse
        let upload = |v: Value| if v["upload"].is_object() { v["upload"].clone() } else { v };
        let id_of = |up: &Value| up["id"].as_str().or(up["id"].as_str()).map(str::to_string);
        let number = |v: &Value| v.as_u64().or(v.as_str().and_then(|s| s.parse().ok()));
        for _ in 0..ROUNDS {
            let up = upload(self.core("POST", &base, Some(&ask)).await?);
            if up["done"] == true {
                return Ok(sha);
            }
            let id = id_of(&up).context("core's upload has no id")?;
            let via = up["via"].as_str().unwrap_or_default().to_ascii_lowercase();
            if via.contains("bucket") {
                let part_size =
                    number(&up["partSize"]).filter(|n| *n > 0).context("core's upload has no part size")?;
                let mut failed = 0;
                for part in up["parts"].as_array().map(Vec::as_slice).unwrap_or_default() {
                    let (Some(n), Some(url)) = (number(&part["number"]), part["url"].as_str()) else {
                        bail!("core's upload has a part without a number or URL");
                    };
                    let offset = n.saturating_sub(1) * part_size;
                    if n == 0 || offset >= size {
                        bail!("core asked for part {n} of {name}, which has {size} bytes");
                    }
                    let put = Part {
                        http: self.http.clone(),
                        inflight: self.inflight.clone(),
                        path: path.to_path_buf(),
                        url: url.to_string(),
                        offset,
                        length: part_size.min(size - offset),
                        retry: self.limits.retry,
                    };
                    if let Err(e) = put.send().await {
                        warn!("uploading {name}: part {n}: {e:#}");
                        failed += 1;
                    }
                }
                if failed == 0 {
                    let (status, out) = self.call("POST", &format!("{base}/{id}:complete"), Some(&json!({}))).await?;
                    if status < 300 {
                        return Ok(sha);
                    }
                    if status != 409 && status != 404 {
                        bail!("completing the upload of {name} -> {status}: {}", cut(&out.to_string(), 300));
                    }
                    warn!("completing the upload of {name} -> {status}: {}", cut(&out.to_string(), 200));
                }
            } else {
                // through core: its bytes from what it has, over HTTPS with the node's token; the last one finishes it
                let mut offset = number(&up["received"]).unwrap_or(0);
                while offset < size {
                    let length = self.limits.chunk.min(size - offset);
                    let chunk = read_range(path, offset, Some(length)).await?;
                    let sent = self
                        .to_core(Method::PUT, &format!("{base}/{id}?offset={offset}"))?
                        .body(chunk)
                        .timeout(PUT_TIMEOUT)
                        .send()
                        .await;
                    let (status, out) = match sent {
                        Ok(r) => (r.status().as_u16(), upload(json_of(&r.bytes().await.unwrap_or_default()))),
                        Err(e) => {
                            debug!("{name}: bytes at {offset}: {}", e.without_url());
                            break; // asked again: core says where it got to
                        }
                    };
                    if status == 409 || status >= 500 {
                        break;
                    }
                    if status >= 400 {
                        bail!("uploading {name} -> {status}: {}", cut(&out.to_string(), 200));
                    }
                    if out["done"] == true {
                        return Ok(sha);
                    }
                    offset = number(&out["received"]).context("core didn't say how much it has")?;
                }
                if offset >= size {
                    let (status, out) = self.call("POST", &format!("{base}/{id}:complete"), Some(&json!({}))).await?;
                    if status < 300 {
                        return Ok(sha);
                    }
                    warn!("completing the upload of {name} -> {status}: {}", cut(&out.to_string(), 200));
                }
            }
            sleep(self.limits.retry).await;
        }
        bail!("gave up uploading {name}")
    }

    // ------------------------------------------------------------ the ways bytes go

    /// One PUT to core. False when core doesn't take it (an older one) or it didn't work: the
    /// resumable way follows.
    async fn put_small(&self, path: &Path, sha: &str, mime: Option<&str>) -> Result<bool> {
        let data = read_range(path, 0, None).await?;
        let mut url = format!("/v1/node/blobs/{sha}");
        if let Some(m) = mime {
            url = format!("{url}?mime={}", encode(m));
        }
        for attempt in 1..=3u32 {
            let sent = self.to_core(Method::PUT, &url)?.body(data.clone()).timeout(SMALL_TIMEOUT).send().await;
            match sent {
                Err(e) => debug!("{}: one-shot upload: {}", file_name(path), e.without_url()),
                Ok(r) if matches!(r.status().as_u16(), 404 | 405) => {
                    // an older core: the resumable way from now on
                    self.one_shot.store(false, Ordering::Relaxed);
                    return Ok(false);
                }
                Ok(r) if r.status().as_u16() < 300 => return Ok(true),
                Ok(r) if r.status().as_u16() < 500 => {
                    let status = r.status().as_u16();
                    bail!("upload {} -> {status}: {}", file_name(path), text_of(r).await);
                }
                Ok(r) => debug!("{}: one-shot upload -> {}", file_name(path), r.status()),
            }
            sleep(self.limits.retry * attempt).await;
        }
        Ok(false)
    }

    /// Chunks to core itself (no bucket), each at the offset core has; a lost one resumes from
    /// wherever core says it got to.
    async fn upload_to_core(
        &self,
        path: &Path,
        ask: &Value,
        start: Value,
        progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<()> {
        let name = file_name(path);
        let size = ask["size"].as_u64().unwrap_or(0);
        if size > 0 && self.token.is_none() {
            bail!("core keeps files itself (no bucket), and they go to it over HTTPS with the node's token, which wasn't given");
        }
        let mut id = start["id"].as_str().context("core's upload has no id")?.to_string();
        let mut offset = start["received"].as_u64().unwrap_or(0);
        let mut failures = 0;
        while offset < size {
            let length = self.limits.chunk.min(size - offset);
            let chunk = read_range(path, offset, Some(length)).await?;
            let sent = self
                .to_core(Method::PUT, &format!("/v1/node/uploads/{id}?offset={offset}"))?
                .body(chunk)
                .timeout(PUT_TIMEOUT)
                .send()
                .await;
            let (status, out) = match sent {
                Ok(r) => (r.status().as_u16(), json_of(&r.bytes().await.unwrap_or_default())),
                Err(e) => {
                    failures += 1;
                    if failures >= CHUNK_TRIES {
                        bail!("uploading {name}: {}", e.without_url());
                    }
                    debug!("{name}: chunk at {offset}: {}", e.without_url());
                    sleep(self.limits.retry).await;
                    let again = self.core("POST", "/v1/node/uploads", Some(ask)).await?;
                    if again["exists"] == true {
                        return Ok(());
                    }
                    id = again["id"].as_str().context("core's upload has no id")?.to_string();
                    offset = again["received"].as_u64().unwrap_or(0);
                    continue;
                }
            };
            if status == 409 {
                // core has a different idea of the offset: resume from there
                failures += 1;
                if failures >= CHUNK_TRIES {
                    bail!("uploading {name}: core and the node never agreed on an offset");
                }
                offset = out["received"].as_u64().with_context(|| format!("upload chunk -> 409: {out}"))?;
                continue;
            }
            if status >= 400 {
                bail!("upload chunk -> {status}: {}", cut(&out.to_string(), 200));
            }
            offset = out["received"].as_u64().context("core didn't say how much it has")?;
            failures = 0;
            progress(fraction(offset, size));
        }
        let (status, out) = self.call("POST", &format!("/v1/node/uploads/{id}/complete"), None).await?;
        if status < 300 {
            return Ok(());
        }
        // the answer may have been lost after it was done: core says so when asked again
        if self.core("POST", "/v1/node/uploads", Some(ask)).await?["exists"] == true {
            return Ok(());
        }
        bail!("completing the upload of {name} -> {status}: {}", cut(&out.to_string(), 300))
    }

    /// The missing parts to their presigned URLs, `parallel` at a time, then core stitches and
    /// checks them. Failed or expired parts get another round: core is asked again and hands out
    /// fresh URLs for what's missing.
    async fn upload_parts(
        &self,
        path: &Path,
        ask: &Value,
        mut start: Value,
        progress: &(dyn Fn(f64) + Send + Sync),
    ) -> Result<()> {
        let name = file_name(path);
        let size = ask["size"].as_u64().unwrap_or(0);
        for _ in 0..ROUNDS {
            let id = start["id"].as_str().context("core's upload has no id")?.to_string();
            let part_size = start["part_size"].as_u64().filter(|n| *n > 0).context("core's upload has no part size")?;
            let mut sent = start["received"].as_u64().unwrap_or(0);
            progress(fraction(sent, size));
            let room = Arc::new(Semaphore::new(self.limits.parallel));
            let mut parts = JoinSet::new();
            for part in start["parts"].as_array().map(Vec::as_slice).unwrap_or_default() {
                let (Some(number), Some(url)) = (part["number"].as_u64(), part["url"].as_str()) else {
                    bail!("core's upload has a part without a number or URL");
                };
                let offset = number.saturating_sub(1) * part_size;
                if number == 0 || offset >= size {
                    bail!("core asked for part {number} of {name}, which has {size} bytes");
                }
                let length = part_size.min(size - offset);
                let put = Part {
                    http: self.http.clone(),
                    inflight: self.inflight.clone(),
                    path: path.to_path_buf(),
                    url: url.to_string(),
                    offset,
                    length,
                    retry: self.limits.retry,
                };
                let room = room.clone();
                parts.spawn(async move {
                    let _turn = room.acquire_owned().await?;
                    put.send().await.with_context(|| format!("part {number}"))?;
                    anyhow::Ok(length)
                });
            }
            let mut failed = 0;
            while let Some(done) = parts.join_next().await {
                match done {
                    Ok(Ok(n)) => {
                        sent += n;
                        progress(fraction(sent, size));
                    }
                    Ok(Err(e)) => {
                        warn!("uploading {name}: {e:#}");
                        failed += 1;
                    }
                    Err(e) => {
                        warn!("uploading {name}: a part's task ended: {e}");
                        failed += 1;
                    }
                }
            }
            if failed == 0 {
                let (status, out) = self.call("POST", &format!("/v1/node/uploads/{id}/complete"), None).await?;
                if status < 300 {
                    return Ok(());
                }
                // 409: some parts never arrived; 404: done already, with the answer lost. Anything
                // else is final.
                if status != 409 && status != 404 {
                    bail!("completing the upload of {name} -> {status}: {}", cut(&out.to_string(), 300));
                }
            } else {
                info!("{name}: {failed} part(s) didn't go; asking core again");
            }
            sleep(self.limits.retry).await;
            start = self.core("POST", "/v1/node/uploads", Some(ask)).await?;
            if start["exists"] == true {
                return Ok(());
            }
            if start["mode"] != "s3" {
                bail!("core stopped taking {name}'s parts for its bucket halfway");
            }
        }
        bail!("gave up uploading {name}")
    }

    // ------------------------------------------------------------ core

    /// A request to core over HTTPS, with the node's token.
    fn to_core(&self, method: Method, path: &str) -> Result<reqwest::RequestBuilder> {
        let Some(token) = &self.token else { bail!("no token for HTTPS calls to core") };
        Ok(self.http.request(method, format!("{}{path}", self.server)).bearer_auth(token))
    }

    /// A JSON call to core over the stream: its status and its body (Null when there's none). A
    /// stream that's down or a 5xx is tried again; core makes uploads and publishes safe to repeat
    /// (an upload resumes, an identical publish is the same version).
    pub(crate) async fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
        let Some(stream) = &self.stream else { return self.call_https(method, path, body).await };
        let raw = body.map(serde_json::value::to_raw_value).transpose()?;
        let mut delay = self.limits.retry;
        let mut attempt = 1;
        loop {
            let last = attempt == CALL_TRIES;
            match stream.call(method, path, &Map::new(), &BTreeMap::new(), raw.as_deref()).await {
                Ok(r) if r.status >= 500 && !last => debug!("{method} {path} -> {}; trying again", r.status),
                Ok(r) => {
                    let out = match r.body {
                        Some(b) => serde_json::from_str(b.get()).unwrap_or(Value::Null),
                        None => Value::Null,
                    };
                    return Ok((r.status, out));
                }
                Err(e @ (CallError::NotConnected | CallError::Lost)) if !last => {
                    debug!("{method} {path}: {e}; trying again")
                }
                Err(e) => bail!("{method} {path}: {}", e.message()),
            }
            sleep(delay).await;
            delay *= 2;
            attempt += 1;
        }
    }

    /// [`Files::call`] without a stream: over HTTPS with the token. A call that didn't connect, or
    /// got a 5xx, is tried again, as over the stream.
    async fn call_https(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
        let verb = Method::from_bytes(method.as_bytes())?;
        let mut delay = self.limits.retry;
        let mut attempt = 1;
        loop {
            let last = attempt == CALL_TRIES;
            let mut req = self.to_core(verb.clone(), path)?.timeout(JSON_TIMEOUT);
            if let Some(b) = body {
                req = req.header(reqwest::header::CONTENT_TYPE, "application/json").body(serde_json::to_vec(b)?);
            }
            match req.send().await {
                Ok(r) if r.status().as_u16() >= 500 && !last => {
                    debug!("{method} {path} -> {}; trying again", r.status())
                }
                Ok(r) => {
                    let status = r.status().as_u16();
                    return Ok((status, json_of(&r.bytes().await.unwrap_or_default())));
                }
                Err(e) if !last => debug!("{method} {path}: {}; trying again", e.without_url()),
                Err(e) => bail!("can't reach {}: {}", self.server, e.without_url()),
            }
            sleep(delay).await;
            delay *= 2;
            attempt += 1;
        }
    }

    /// [`Files::call`], with core's errors as errors.
    pub async fn core(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let (status, out) = self.call(method, path, body).await?;
        if status >= 400 {
            let detail = out.get("detail").map(|d| d.as_str().map(str::to_string).unwrap_or_else(|| d.to_string()));
            bail!("{method} {path} -> {status}: {}", cut(&detail.unwrap_or_else(|| out.to_string()), 300));
        }
        Ok(out)
    }
}

/// One part to its presigned URL: the URL carries its own auth, so no token goes with it.
struct Part {
    http: reqwest::Client,
    inflight: Arc<Semaphore>,
    path: PathBuf,
    url: String,
    offset: u64,
    length: u64,
    retry: Duration,
}

impl Part {
    async fn send(&self) -> Result<()> {
        let data = read_range(&self.path, self.offset, Some(self.length)).await?;
        let mut delay = self.retry;
        let mut last = String::new();
        for attempt in 1..=PART_TRIES {
            let sent = {
                let _slot = self.inflight.acquire().await?;
                self.http.put(&self.url).body(data.clone()).timeout(PUT_TIMEOUT).send().await
            };
            match sent {
                Ok(r) if r.status().is_success() => return Ok(()),
                // an expired URL or an aborted upload: core sorts it out next round
                Ok(r) if matches!(r.status().as_u16(), 400 | 403 | 404) => bail!("the bucket said {}", r.status()),
                Ok(r) => last = format!("the bucket said {}", r.status()),
                // never the URL: it's a credential for half a day
                Err(e) => last = e.without_url().to_string(),
            }
            if attempt < PART_TRIES {
                sleep(delay).await;
                delay *= 2;
            }
        }
        bail!("{last}")
    }
}

/// HTTPS on the node's TLS config (the system's roots, aws-lc-rs; core's host on its pin alone, when agent.toml
/// has one), HTTP/1.1.
pub(crate) fn http_client(parallel: usize) -> reqwest::Client {
    http_client_for(parallel, crate::pinned::Pin::here())
}

fn http_client_for(parallel: usize, pin: Result<Option<crate::pinned::Pin>>) -> reqwest::Client {
    let tls = pin.and_then(|pin| stream::tls_config_for(pin.as_ref())).unwrap_or_else(|e| {
        warn!("files: {e:#}; uploads over HTTPS will fail");
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("aws-lc-rs has TLS 1.2 and 1.3")
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
        Arc::new(config)
    });
    reqwest::Client::builder()
        .use_preconfigured_tls((*tls).clone())
        .connect_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(parallel)
        .build()
        .expect("a client on a rustls config always builds")
}

/// The file `given` names, if it's inside one of `roots` (each already canonical). Symlinks and
/// `..` are followed first, so neither leads out.
pub(crate) fn inside(given: &Path, roots: &[PathBuf]) -> Result<PathBuf> {
    if !given.is_absolute() {
        bail!("{}: give the full path", given.display());
    }
    let real = given.canonicalize().with_context(|| format!("{}: no such file", given.display()))?;
    if !real.is_file() {
        bail!("{} isn't a file", given.display());
    }
    if !roots.iter().any(|r| real.starts_with(r)) {
        // which folders it may, so the sender can move the file there (loupe, thread 649 [18070]; MB-593)
        let may = folders(roots, &crate::config::home());
        bail!("{} is outside the folders this may publish from: {may}", given.display());
    }
    Ok(real)
}

/// Folders as people type them: `~/…` under `home`.
fn folders(roots: &[PathBuf], home: &Path) -> String {
    let shown: Vec<String> = roots
        .iter()
        .map(|r| match r.strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => r.display().to_string(),
        })
        .collect();
    shown.join(", ")
}

/// A file's sha256 (hex) and size, read off the async threads.
async fn hash_file(path: &Path) -> Result<(String, u64)> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut f = std::fs::File::open(&path).with_context(|| format!("opening {}", path.display()))?;
        let (mut h, mut size, mut buf) = (Sha256::new(), 0u64, vec![0u8; 1 << 22]);
        loop {
            let n = f.read(&mut buf).with_context(|| format!("reading {}", path.display()))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            size += n as u64;
        }
        Ok((format!("{:x}", h.finalize()), size))
    })
    .await?
}

/// `length` bytes of a file from `offset` (to the end when None), read off the async threads.
async fn read_range(path: &Path, offset: u64, length: Option<u64>) -> Result<Vec<u8>> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut f = std::fs::File::open(&path).with_context(|| format!("opening {}", path.display()))?;
        f.seek(SeekFrom::Start(offset))?;
        let mut data = Vec::new();
        match length {
            Some(n) => {
                data.resize(n as usize, 0);
                f.read_exact(&mut data).with_context(|| format!("{} got shorter while uploading", path.display()))?;
            }
            None => {
                f.read_to_end(&mut data)?;
            }
        }
        Ok(data)
    })
    .await?
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn fraction(sent: u64, size: u64) -> f64 {
    if size == 0 {
        1.0
    } else {
        (sent as f64 / size as f64).min(1.0)
    }
}

fn json_of(bytes: &[u8]) -> Value {
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(bytes).into_owned()))
}

async fn text_of(r: reqwest::Response) -> String {
    cut(&String::from_utf8_lossy(&r.bytes().await.unwrap_or_default()), 200)
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A query value, percent-encoded.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// A board on your Wi-Fi (MB-1012): with agent.toml's pin, files go only to core's key; a pin for a server
    /// that isn't on your network gets a client that trusts nothing; no pin, the system's roots as before.
    #[tokio::test]
    async fn with_a_pin_files_go_to_that_key_alone() {
        use crate::pinned::tests::{board, KEY_A, KEY_B, OTHER, PIN, PINNED};
        use crate::pinned::{Pin, KEY_CHANGED};
        let pin = || Ok(Pin::new("https://127.0.0.1:8443", Some(PIN)).unwrap());
        let get = |client: reqwest::Client, url: String| async move {
            client.get(format!("{url}/x")).send().await.map(|r| r.status().as_u16()).map_err(|e| format!("{e:?}"))
        };
        assert_eq!(get(http_client_for(1, pin()), board(PINNED, KEY_A)).await, Ok(200));
        let e = get(http_client_for(1, pin()), board(OTHER, KEY_B)).await.unwrap_err();
        assert!(e.contains(KEY_CHANGED), "{e}");
        let e = get(http_client_for(1, Ok(None)), board(PINNED, KEY_A)).await.unwrap_err();
        assert!(!e.contains(KEY_CHANGED) && e.contains("InvalidCertificate"), "{e}");
        let off_network = Pin::new("https://acme.pointman.ai", Some(PIN)).map(|_| None);
        let e = get(http_client_for(1, off_network), board(PINNED, KEY_A)).await.unwrap_err();
        assert!(!e.contains("200"), "{e}");
    }

    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::proto::Offer;

    fn limits(parallel: usize) -> Limits {
        Limits { parallel, part_size: 1000, small: 100, chunk: 512, retry: Duration::from_millis(5) }
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
            let d = std::env::temp_dir().join(format!("mb-files-{tag}-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }

        fn file(&self, name: &str, data: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, data).unwrap();
            p
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 13) as u8).collect()
    }

    fn sha(data: &[u8]) -> String {
        format!("{:x}", Sha256::digest(data))
    }

    /// Core's calls over the stream, as (method, path, body), answered by `answer`.
    type Calls = Arc<Mutex<Vec<(String, String, Value)>>>;

    fn fake_core(stream: &Arc<Stream>, answer: impl Fn(&str, &str, &Value) -> (u16, Value) + Send + 'static) -> Calls {
        let mut frames = stream.connect_for_test();
        let calls: Calls = Arc::default();
        let (s, seen) = (stream.clone(), calls.clone());
        tokio::spawn(async move {
            while let Some(frame) = frames.recv().await {
                let f: Value = crate::stream::Stream::today_for_test(&frame);
                if f["t"] != "call" {
                    continue;
                }
                let (method, path) = (f["method"].as_str().unwrap(), f["path"].as_str().unwrap());
                seen.lock().unwrap().push((method.into(), path.into(), f["body"].clone()));
                let (status, body) = answer(method, path, &f["body"]);
                s.answer_for_test(f["id"].as_u64().unwrap(), status, &body);
            }
        });
        calls
    }

    #[derive(Debug, Clone)]
    struct Req {
        method: String,
        target: String,
        auth: Option<String>,
        content_type: Option<String>,
        body: Vec<u8>,
    }

    /// A small HTTP/1.1 server (the bucket, or core's HTTPS side): each request answered by
    /// `answer` after `delay`, with how many were in flight at once.
    struct Http {
        url: String,
        seen: Arc<Mutex<Vec<Req>>>,
        most_at_once: Arc<AtomicUsize>,
    }

    async fn http(delay: Duration, answer: impl Fn(&Req) -> (u16, String) + Send + Sync + 'static) -> Http {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (seen, now, most) =
            (Arc::<Mutex<Vec<Req>>>::default(), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let answer = Arc::new(answer);
        let out = Http { url, seen: seen.clone(), most_at_once: most.clone() };
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = listener.accept().await.unwrap();
                let (answer, seen, now, most) = (answer.clone(), seen.clone(), now.clone(), most.clone());
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    loop {
                        let head = loop {
                            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break i + 4;
                            }
                            if sock.read_buf(&mut buf).await.unwrap_or(0) == 0 {
                                return;
                            }
                        };
                        let text = String::from_utf8_lossy(&buf[..head]).into_owned();
                        let mut lines = text.split("\r\n");
                        let mut first = lines.next().unwrap().split(' ');
                        let (method, target) = (first.next().unwrap().to_string(), first.next().unwrap().to_string());
                        let headers: HashMap<String, String> = lines
                            .filter_map(|l| l.split_once(':'))
                            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                            .collect();
                        let length: usize = headers.get("content-length").map_or(0, |n| n.parse().unwrap());
                        while buf.len() < head + length {
                            if sock.read_buf(&mut buf).await.unwrap_or(0) == 0 {
                                return;
                            }
                        }
                        let body = buf[head..head + length].to_vec();
                        buf.drain(..head + length);
                        let req = Req {
                            method,
                            target,
                            auth: headers.get("authorization").cloned(),
                            content_type: headers.get("content-type").cloned(),
                            body,
                        };
                        let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(n, Ordering::SeqCst);
                        tokio::time::sleep(delay).await;
                        let (status, text) = answer(&req);
                        now.fetch_sub(1, Ordering::SeqCst);
                        seen.lock().unwrap().push(req);
                        let reply = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{text}", text.len());
                        if sock.write_all(reply.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        out
    }

    /// Core with a bucket: `parts` says which parts each ask hands out, and complete checks the
    /// bucket has every byte.
    fn bucket_core(
        stream: &Arc<Stream>,
        bucket: &Http,
        data: Vec<u8>,
        part_size: u64,
        parts: impl Fn(usize) -> Vec<u64> + Send + 'static,
    ) -> Calls {
        let (url, seen) = (bucket.url.clone(), bucket.seen.clone());
        let asks = AtomicUsize::new(0);
        fake_core(stream, move |method, path, _| match (method, path) {
            ("POST", "/v1/node/uploads") => {
                let n = asks.fetch_add(1, Ordering::SeqCst);
                let want = parts(n);
                let count = (data.len() as u64).div_ceil(part_size);
                let received: u64 = (1..=count)
                    .filter(|p| !want.contains(p))
                    .map(|p| part_size.min(data.len() as u64 - (p - 1) * part_size))
                    .sum();
                let parts: Vec<Value> =
                    want.iter().map(|p| json!({"number": p, "url": format!("{url}/p/{p}?ask={n}")})).collect();
                (
                    200,
                    json!({"exists": false, "id": "u1", "mode": "s3", "part_size": part_size,
                             "part_count": count, "received": received, "parts": parts}),
                )
            }
            ("POST", "/v1/node/uploads/u1/complete") => {
                let mut got: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
                for r in seen.lock().unwrap().iter().filter(|r| r.method == "PUT") {
                    let p: u64 = r.target[3..].split('?').next().unwrap().parse().unwrap();
                    got.insert(p, r.body.clone());
                }
                if got.into_values().flatten().collect::<Vec<u8>>() == data {
                    (200, json!({"sha256": sha(&data)}))
                } else {
                    (409, json!({"error": "parts missing"}))
                }
            }
            _ => (404, json!({"detail": "not here"})),
        })
    }

    #[tokio::test]
    async fn a_big_file_goes_to_the_bucket_in_parts_side_by_side() {
        let dir = Scratch::new("parts");
        let data = bytes(4500); // 5 parts of 1000, the last one short
        let path = dir.file("big.mov", &data);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let bucket =
            http(Duration::from_millis(40), |r| (if r.auth.is_none() { 200 } else { 400 }, String::new())).await;
        let calls = bucket_core(&stream, &bucket, data.clone(), 1000, |_| vec![1, 2, 3, 4, 5]);
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(3));

        let seen = Mutex::new(Vec::new());
        let got = files.upload(&path, Some("video/quicktime"), &|f| seen.lock().unwrap().push(f)).await.unwrap();

        assert_eq!(got, sha(&data));
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(
            calls[0].2,
            json!({"sha256": sha(&data), "size": 4500, "mime": "video/quicktime", "direct": true, "part_size": 1000})
        );
        assert_eq!(calls[1].1, "/v1/node/uploads/u1/complete");
        // three at a time, never more, and never the token
        assert_eq!(bucket.most_at_once.load(Ordering::SeqCst), 3);
        assert!(bucket.seen.lock().unwrap().iter().all(|r| r.auth.is_none()));
        let seen = seen.into_inner().unwrap();
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
        assert_eq!((seen[0], *seen.last().unwrap()), (0.0, 1.0));
    }

    #[tokio::test]
    async fn a_workspace_upload_over_16_mib_goes_to_the_bucket_as_core_says() {
        let dir = Scratch::new("ws-parts");
        let data = bytes(17 << 20);
        let path = dir.file("run-1.log.gz", &data);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let bucket = http(Duration::ZERO, |_| (200, String::new())).await;
        let url = bucket.url.clone();
        // /v1's CreateUploadResponse as core's JSON has it: camelCase names, an int64 as a string
        // as core routes it: CompleteUpload is `{upload}:complete`, and anything else under it isn't there
        let calls = fake_core(&stream, move |_, path, _| {
            if path.ends_with("/upl_1:complete") {
                return (200, json!({}));
            }
            if path.ends_with("/complete") {
                return (404, json!({"detail": "Not Found"}));
            }
            let parts: Vec<Value> = (1..=3).map(|n| json!({"number": n, "url": format!("{url}/p/{n}")})).collect();
            let up = json!({"id": "upl_1", "via": "VIA_BUCKET", "partSize": "8388608", "parts": parts});
            (200, json!({ "upload": up }))
        });
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(3));

        let got = files.upload_to_workspace("ws_1", &path, Some("application/gzip")).await.unwrap();

        assert_eq!(got, sha(&data));
        assert_eq!(calls.lock().unwrap().last().unwrap().1, "/v1/workspaces/ws_1/uploads/upl_1:complete");
        let mut puts = bucket.seen.lock().unwrap().clone();
        puts.sort_by(|a, b| a.target.cmp(&b.target));
        assert!(puts.into_iter().flat_map(|r| r.body).eq(data));
    }

    #[tokio::test]
    async fn a_workspace_upload_core_has_every_byte_of_is_completed() {
        let dir = Scratch::new("ws-whole");
        let data = bytes(900);
        let path = dir.file("run-1.log.gz", &data);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        // the bytes went up before, but the upload was never finished
        let calls = fake_core(&stream, |_, path, _| match path {
            "/v1/workspaces/ws_1/uploads" => {
                (200, json!({"upload": {"id": "upl_1", "via": "VIA_CORE", "received": "900"}}))
            }
            "/v1/workspaces/ws_1/uploads/upl_1:complete" => (200, json!({})),
            _ => (404, json!({"detail": "Not Found"})),
        });
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(3));

        let got = files.upload_to_workspace("ws_1", &path, Some("application/gzip")).await.unwrap();

        assert_eq!(got, sha(&data));
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn parts_that_fail_are_asked_for_again_with_fresh_urls() {
        let dir = Scratch::new("again");
        let data = bytes(3000);
        let path = dir.file("clip.mp4", &data);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        // part 2's first URL has expired
        let bucket =
            http(Duration::ZERO, |r| (if r.target.starts_with("/p/2?ask=0") { 403 } else { 200 }, String::new())).await;
        let calls = bucket_core(&stream, &bucket, data.clone(), 1000, |n| if n == 0 { vec![1, 2, 3] } else { vec![2] });
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));

        assert_eq!(files.upload(&path, None, &|_| {}).await.unwrap(), sha(&data));
        let paths: Vec<String> = calls.lock().unwrap().iter().map(|c| c.1.clone()).collect();
        assert_eq!(paths, ["/v1/node/uploads", "/v1/node/uploads", "/v1/node/uploads/u1/complete"]);
        let puts: Vec<String> = bucket.seen.lock().unwrap().iter().map(|r| r.target.clone()).collect();
        assert_eq!(puts.iter().filter(|t| t.starts_with("/p/2")).count(), 2, "{puts:?}");
    }

    #[tokio::test]
    async fn parts_the_bucket_keeps_failing_end_in_an_error() {
        let dir = Scratch::new("fails");
        let path = dir.file("clip.mp4", &bytes(2000));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let bucket = http(Duration::ZERO, |_| (403, String::new())).await;
        bucket_core(&stream, &bucket, bytes(2000), 1000, |_| vec![1, 2]);
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));

        let e = files.upload(&path, None, &|_| {}).await.unwrap_err();
        assert!(e.to_string().contains("gave up uploading clip.mp4"), "{e:#}");
    }

    #[tokio::test]
    async fn without_a_stream_every_call_goes_over_https_with_the_token() {
        let dir = Scratch::new("https");
        let data = bytes(2500);
        let path = dir.file("clip.mov", &data);
        let core = http(Duration::ZERO, |r| match (r.method.as_str(), r.target.as_str()) {
            ("POST", "/v1/node/uploads") => (200, json!({"exists": false, "id": "u1", "received": 0}).to_string()),
            ("PUT", t) if t.starts_with("/v1/node/uploads/u1?offset=") => {
                let offset: usize = t.rsplit('=').next().unwrap().parse().unwrap();
                (200, json!({"received": offset + r.body.len()}).to_string())
            }
            ("POST", "/v1/node/uploads/u1/complete") => (200, "{}".into()),
            ("POST", "/v1/node/publish") => (200, json!({"asset_id": 7}).to_string()),
            _ => (404, String::new()),
        })
        .await;
        let mut l = limits(4);
        l.small = 10;
        let files = Files::with_limits(None, Some("tok".into()), core.url.clone(), l);

        assert_eq!(files.upload(&path, Some("video/quicktime"), &|_| {}).await.unwrap(), sha(&data));
        let out = files.core("POST", "/v1/node/publish", Some(&json!({"files": []}))).await.unwrap();
        assert_eq!(out["asset_id"], 7);
        let seen = core.seen.lock().unwrap();
        let calls: Vec<String> = seen.iter().map(|r| format!("{} {}", r.method, r.target)).collect();
        assert_eq!(calls.first().unwrap(), "POST /v1/node/uploads");
        assert!(calls.contains(&"POST /v1/node/uploads/u1/complete".to_string()), "{calls:?}");
        assert_eq!(calls.last().unwrap(), "POST /v1/node/publish");
        let chunks: usize = seen.iter().filter(|r| r.method == "PUT").map(|r| r.body.len()).sum();
        assert_eq!(chunks, 2500);
        assert!(seen.iter().all(|r| r.auth.as_deref() == Some("Bearer tok")));
        assert_eq!(seen[0].content_type.as_deref(), Some("application/json"));
    }

    #[tokio::test]
    async fn bytes_core_has_are_never_sent() {
        let dir = Scratch::new("exists");
        let path = dir.file("same.png", &bytes(500));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let calls = fake_core(&stream, |_, _, _| (200, json!({"exists": true})));
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));

        let last = Mutex::new(0.0);
        assert_eq!(files.upload(&path, None, &|f| *last.lock().unwrap() = f).await.unwrap(), sha(&bytes(500)));
        assert_eq!(calls.lock().unwrap().len(), 1);
        assert_eq!(*last.lock().unwrap(), 1.0);
    }

    #[tokio::test]
    async fn a_small_file_goes_to_core_in_one_put_with_the_token() {
        let dir = Scratch::new("small");
        let data = bytes(60);
        let path = dir.file("thumb.png", &data);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let calls = fake_core(&stream, |_, _, _| (500, Value::Null));
        let core = http(Duration::ZERO, |_| (200, "{}".into())).await;
        let files = Files::with_limits(Some(stream), Some("tok".into()), format!("{}/", core.url), limits(4));

        assert_eq!(files.upload(&path, Some("image/png"), &|_| {}).await.unwrap(), sha(&data));
        assert!(calls.lock().unwrap().is_empty());
        let seen = core.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].method, "PUT");
        assert_eq!(seen[0].target, format!("/v1/node/blobs/{}?mime=image%2Fpng", sha(&data)));
        assert_eq!(seen[0].auth.as_deref(), Some("Bearer tok"));
        assert_eq!(seen[0].body, data);
    }

    #[tokio::test]
    async fn an_older_core_without_one_put_gets_the_resumable_way_from_then_on() {
        let dir = Scratch::new("older");
        let (a, b) = (dir.file("a.png", &bytes(60)), dir.file("b.png", &bytes(70)));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let calls = fake_core(&stream, |_, _, _| (200, json!({"exists": true})));
        let core = http(Duration::ZERO, |_| (404, "{\"detail\": \"Not Found\"}".into())).await;
        let files = Files::with_limits(Some(stream), Some("tok".into()), core.url.clone(), limits(4));

        files.upload(&a, None, &|_| {}).await.unwrap();
        files.upload(&b, None, &|_| {}).await.unwrap();
        assert_eq!(core.seen.lock().unwrap().len(), 1, "asked once, then remembered");
        assert_eq!(calls.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn without_a_bucket_chunks_go_to_core_from_the_offset_it_has() {
        let dir = Scratch::new("chunks");
        let data = bytes(1300);
        let path = dir.file("cut.mov", &data);
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        // core already has the first 512 bytes from a try that was cut off, but says 0 at first
        let stored = Arc::new(Mutex::new(data[..512].to_vec()));
        let core = {
            let stored = stored.clone();
            http(Duration::ZERO, move |r| {
                let offset: usize = r.target.split("offset=").nth(1).unwrap().parse().unwrap();
                let mut s = stored.lock().unwrap();
                if r.target.starts_with("/v1/node/uploads/u2?") && r.auth.as_deref() == Some("Bearer tok") {
                    if offset != s.len() {
                        return (409, json!({"received": s.len(), "error": "offset mismatch"}).to_string());
                    }
                    s.extend_from_slice(&r.body);
                    return (200, json!({"received": s.len()}).to_string());
                }
                (404, String::new())
            })
            .await
        };
        let calls = {
            let (stored, data) = (stored.clone(), data.clone());
            fake_core(&stream, move |_, path, _| match path {
                "/v1/node/uploads" => (200, json!({"exists": false, "id": "u2", "received": 0})),
                "/v1/node/uploads/u2/complete" if *stored.lock().unwrap() == data => (200, json!({"sha256": "x"})),
                _ => (400, json!({"detail": "doesn't match"})),
            })
        };
        let files = Files::with_limits(Some(stream), Some("tok".into()), core.url.clone(), limits(4));

        let seen = Mutex::new(Vec::new());
        assert_eq!(files.upload(&path, None, &|f| seen.lock().unwrap().push(f)).await.unwrap(), sha(&data));
        let targets: Vec<String> = core.seen.lock().unwrap().iter().map(|r| r.target.clone()).collect();
        assert_eq!(
            targets,
            ["/v1/node/uploads/u2?offset=0", "/v1/node/uploads/u2?offset=512", "/v1/node/uploads/u2?offset=1024"]
        );
        assert_eq!(calls.lock().unwrap().last().unwrap().1, "/v1/node/uploads/u2/complete");
        assert_eq!(*seen.lock().unwrap(), [1024.0 / 1300.0, 1.0, 1.0]);
    }

    #[tokio::test]
    async fn without_a_bucket_or_a_token_a_file_cant_go() {
        let dir = Scratch::new("notoken");
        let path = dir.file("cut.mov", &bytes(300));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        fake_core(&stream, |_, _, _| (200, json!({"exists": false, "id": "u3", "received": 0})));
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));
        let e = files.upload(&path, None, &|_| {}).await.unwrap_err();
        assert!(e.to_string().contains("node's token"), "{e:#}");
    }

    #[tokio::test]
    async fn publish_uploads_each_file_once_and_swaps_in_its_sha256() {
        let dir = Scratch::new("publish");
        let (video, poster) = (dir.file("cut.mp4", &bytes(400)), dir.file("poster.jpg", &bytes(30)));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let calls = fake_core(&stream, |_, path, body| match path {
            "/v1/node/uploads" => (200, json!({"exists": true})),
            "/v1/node/publish" => (200, json!({"asset_id": 7, "version_id": 9, "number": 1, "got": body})),
            _ => (404, Value::Null),
        });
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));
        let body = json!({
            "project": {"slug": "jev"}, "asset": {"path": "jev/cut.mp4", "kind": "video"}, "caption": "v1",
            "files": [
                {"role": "video", "file": video, "mime": "video/mp4"},
                {"role": "poster", "file": poster, "name": "Poster", "path": "_up/poster.jpg"},
                {"role": "thumb", "file": poster},
                {"role": "waveform", "sha256": "ab".repeat(32), "name": "w.png"},
            ],
        });

        let out = files.publish(body, std::slice::from_ref(&dir.0)).await.unwrap();

        assert_eq!((out["asset_id"].clone(), out["number"].clone()), (json!(7), json!(1)));
        assert_eq!(
            out["got"]["files"],
            json!([
                {"role": "video", "sha256": sha(&bytes(400)), "mime": "video/mp4", "name": "cut.mp4", "size": 400},
                {"role": "poster", "sha256": sha(&bytes(30)), "name": "Poster", "path": "_up/poster.jpg", "size": 30},
                {"role": "thumb", "sha256": sha(&bytes(30)), "name": "poster.jpg", "size": 30},
                {"role": "waveform", "sha256": "ab".repeat(32), "name": "w.png"},
            ])
        );
        assert_eq!(out["got"]["caption"], "v1");
        let paths: Vec<String> = calls.lock().unwrap().iter().map(|c| c.1.clone()).collect();
        assert_eq!(paths, ["/v1/node/uploads", "/v1/node/uploads", "/v1/node/publish"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn publish_refuses_a_file_outside_its_roots_before_sending_anything() {
        let (dir, elsewhere) = (Scratch::new("roots"), Scratch::new("elsewhere"));
        let ok = dir.file("ok.png", &bytes(10));
        let secret = elsewhere.file("secret.txt", b"no");
        std::os::unix::fs::symlink(&secret, dir.0.join("link.txt")).unwrap();
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let calls = fake_core(&stream, |_, _, _| (200, json!({"exists": true})));
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));

        let roots = [dir.0.clone()];
        for bad in [
            secret.clone(),
            dir.0.join("link.txt"),
            dir.0.join("..").join(elsewhere.0.file_name().unwrap()).join("secret.txt"),
            PathBuf::from("ok.png"),
            dir.0.join("missing.png"),
            dir.0.clone(),
        ] {
            let body = json!({"project": {"slug": "p"}, "asset": {"path": "a"},
                              "files": [{"role": "image", "file": ok}, {"role": "image", "file": bad}]});
            let e = files.publish(body, &roots).await.unwrap_err();
            assert!(format!("{e:#}").starts_with("files[1]"), "{bad:?}: {e:#}");
        }
        let e = files.publish(json!({"files": [{"role": "image"}]}), &roots).await.unwrap_err();
        assert!(e.to_string().contains("needs `file`"), "{e:#}");
        assert!(files.publish(json!({"project": {}}), &roots).await.is_err());
        assert!(calls.lock().unwrap().is_empty(), "nothing sent");
    }

    #[tokio::test]
    async fn publish_passes_on_cores_refusal() {
        let dir = Scratch::new("refused");
        let f = dir.file("x.png", &bytes(10));
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        fake_core(&stream, |_, path, _| match path {
            "/v1/node/uploads" => (200, json!({"exists": true})),
            _ => (400, json!({"detail": "unknown kind 'nope'"})),
        });
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));
        let body = json!({"project": {"slug": "p"}, "asset": {"path": "a", "kind": "nope"},
                          "files": [{"role": "image", "file": f}]});
        let e = files.publish(body, std::slice::from_ref(&dir.0)).await.unwrap_err();
        assert_eq!(e.to_string(), "POST /v1/node/publish -> 400: unknown kind 'nope'");
    }

    #[tokio::test]
    async fn a_stream_thats_down_is_waited_for_then_given_up_on() {
        let dir = Scratch::new("down");
        let f = dir.file("x.mov", &bytes(300));
        let stream = Stream::with_wait(Duration::from_millis(20), Offer::default());
        let files = Files::with_limits(Some(stream), None, "http://core.invalid".into(), limits(4));
        let e = files.upload(&f, None, &|_| {}).await.unwrap_err();
        assert!(e.to_string().contains("isn't connected to core"), "{e:#}");
    }

    #[tokio::test]
    async fn put_gzip_sends_gzipped_json_with_the_token_and_gives_back_cores_answer() {
        let stream = Stream::with_wait(Duration::from_millis(200), Offer::default());
        let core = http(Duration::ZERO, |r| {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&r.body[..]), &mut text).unwrap();
            let got: Value = serde_json::from_str(&text).unwrap();
            if r.method == "PUT" && r.target == "/v1/node/agent/index" && got["root"] == "~/dailies" {
                (200, json!({"files": got["files"].as_array().unwrap().len()}).to_string())
            } else {
                (422, json!({"detail": "no"}).to_string())
            }
        })
        .await;
        let files = Files::with_limits(Some(stream.clone()), Some("tok".into()), core.url.clone(), limits(4));

        let body = json!({"root": "~/dailies", "files": [{"path": "a.mov"}, {"path": "b.mov"}]});
        assert_eq!(files.put_gzip("/v1/node/agent/index", &body).await.unwrap(), (200, json!({"files": 2})));
        assert_eq!(files.put_gzip("/v1/node/agent/index", &json!({"root": "x"})).await.unwrap().0, 422);
        let seen = core.seen.lock().unwrap().clone();
        assert_eq!(seen[0].content_type.as_deref(), Some("application/gzip"));
        assert_eq!(seen[0].auth.as_deref(), Some("Bearer tok"));

        for bad in ["/api/x", "/v1/../api/admin", "https://elsewhere/v1/x"] {
            assert!(files.put_gzip(bad, &body).await.is_err(), "{bad}");
        }
        let anonymous = Files::with_limits(Some(stream), None, core.url.clone(), limits(4));
        assert!(anonymous.put_gzip("/v1/node/agent/index", &body).await.is_err());
    }

    /// Not random, but never the same twice and not compressible: bytes core can't have yet.
    fn noise(n: usize) -> Vec<u8> {
        let mut x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    /// End to end against a real local core (scripts/e2e_files.py starts one, then runs this): a
    /// 50 MB file and a small one go up through a real stream and are published as one asset, then
    /// the 50 MB one again, which core already has. What happened goes to `MB_FILES_E2E_OUT` for the
    /// script to check against core.
    #[tokio::test]
    #[ignore = "needs a local core: scripts/e2e_files.py"]
    async fn e2e_uploads_and_publishes_to_a_local_core() {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} isn't set: run scripts/e2e_files.py"));
        let server = var("MB_FILES_E2E_SERVER");
        let token = std::fs::read_to_string(var("MB_FILES_E2E_TOKEN_FILE")).unwrap().trim().to_string();
        let stream = Stream::new(Offer::default());
        let link = stream::Link {
            url: crate::config::stream_url(&server).unwrap(),
            token: token.clone(),
            name: "files-e2e".into(),
            machine: "files-e2e".into(),
            tls: None,
            config: None,
        };
        let (orders, _orders) = tokio::sync::mpsc::unbounded_channel();
        let (stop, shutdown) = tokio::sync::watch::channel(false);
        let connection = tokio::spawn(stream.clone().run(link, orders, shutdown));
        let files = Files::new(stream, Some(token), server);
        let dir = Scratch::new("e2e");
        let big = dir.file("big.mov", &noise(50_000_000));
        let small = dir.file("poster.jpg", &noise(20_000));

        let started = Instant::now();
        let body = json!({
            "project": {"slug": "files-e2e"}, "asset": {"path": "files-e2e/big.mov", "kind": "video"},
            "caption": "Rust node files e2e",
            "files": [{"role": "video", "file": big, "mime": "video/quicktime"},
                      {"role": "poster", "file": small, "mime": "image/jpeg"}],
        });
        let answer = files.publish(body, std::slice::from_ref(&dir.0)).await.unwrap();
        let publish_s = started.elapsed().as_secs_f64();
        let again = Instant::now();
        let seen = Mutex::new(Vec::new());
        files.upload(&big, Some("video/quicktime"), &|f| seen.lock().unwrap().push(f)).await.unwrap();
        let again_s = again.elapsed().as_secs_f64();

        let out = json!({
            "answer": answer,
            "files": [{"role": "video", "sha256": hash_file(&big).await.unwrap().0, "size": 50_000_000},
                      {"role": "poster", "sha256": hash_file(&small).await.unwrap().0, "size": 20_000}],
            "publish_s": publish_s, "again_s": again_s, "again_progress": *seen.lock().unwrap(),
        });
        std::fs::write(var("MB_FILES_E2E_OUT"), out.to_string()).unwrap();
        stop.send_replace(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), connection).await;
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("image/png"), "image%2Fpng");
        assert_eq!(encode("text/html; charset=utf-8"), "text%2Fhtml%3B%20charset%3Dutf-8");
    }

    #[tokio::test]
    async fn hashes_match_sha256sum() {
        let dir = Scratch::new("hash");
        let p = dir.file("abc", b"abc");
        let (h, n) = hash_file(&p).await.unwrap();
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(n, 3);
    }

    #[test]
    fn a_file_outside_the_folders_says_which_it_may_send_from() {
        let root = std::env::temp_dir().join(format!("mb-593-{}", std::process::id()));
        let (send, elsewhere) = (root.join("send"), root.join("elsewhere"));
        std::fs::create_dir_all(&send).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(send.join("ok.sh"), "x").unwrap();
        std::fs::write(elsewhere.join("heavy.sh"), "x").unwrap();
        let roots = vec![send.canonicalize().unwrap()];
        assert!(inside(&send.join("ok.sh"), &roots).is_ok());
        let why = inside(&elsewhere.join("heavy.sh"), &roots).unwrap_err().to_string();
        let _ = std::fs::remove_dir_all(&root);
        let at = roots[0].display().to_string();
        assert!(why.ends_with(&format!("heavy.sh is outside the folders this may publish from: {at}")), "{why}");
        let roots = [PathBuf::from("/Users/j/Documents/youtube"), PathBuf::from("/opt/renders")];
        assert_eq!(folders(&roots, Path::new("/Users/j")), "~/Documents/youtube, /opt/renders");
    }
}
