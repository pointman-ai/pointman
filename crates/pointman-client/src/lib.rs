//! Core's API for an app (the Mac app's GPUI, which has no tokio): [`Client::call`] runs a /v1 method by its proto
//! name (`"ListThreads"`) and [`Client::events`] follows core's events, reconnecting by itself. Both do their I/O on a
//! tokio runtime the [`Client`] owns, so the futures they give are plain ones, awaitable from any executor.
//!
//! The routes are the node CLI's (doors.rs, route.rs: the same derivation from the .proto files), the requests and
//! answers [`pb`]'s messages in protobuf's standard JSON.

pub mod doors;
mod error;
mod events;
mod guard;
mod http;
pub mod route;
mod upload;

use std::sync::{Arc, Mutex, OnceLock};

use serde::de::DeserializeOwned;
use serde::Serialize;

pub use error::Error;
pub use events::{Heard, Upstream};
pub use guard::{For, Writes, lock_process, stricter};
pub use upload::{Bytes, FileBytes, Uploaded};
pub use pointman_types::pb;

/// A connection's settings and the runtime its I/O runs on. Cheap to clone; its calls and streams end with the last
/// clone (dropping the last one from inside an async task of its own runtime is the only thing it can't take).
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) base: String,
    pub(crate) token: String,
    /// The caller's workspace, found once (`GetMe`) for a method that acts in one.
    pub(crate) workspace: Mutex<Option<String>>,
    /// what it may write (guard.rs); the process's lock holds it too
    pub(crate) writes: Arc<Mutex<Writes>>,
    pub(crate) agent: OnceLock<Result<ureq::Agent, Error>>,
    pub(crate) rt: tokio::runtime::Runtime,
}

impl Inner {
    pub(crate) fn effective_writes(&self) -> Writes {
        guard::stricter(&self.writes.lock().unwrap(), &guard::process())
    }
}

impl Client {
    /// A client for core at `base_url` (`https://…`, no trailing slash needed) with `token`. Nothing connects until
    /// the first call. Starts its runtime's two worker threads.
    pub fn new(base_url: &str, token: &str) -> Client {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("pointman-client")
            .enable_all()
            .build()
            .expect("a tokio runtime");
        Client {
            inner: Arc::new(Inner {
                base: base_url.trim().trim_end_matches('/').to_string(),
                token: token.to_string(),
                workspace: Mutex::new(None),
                writes: Arc::new(Mutex::new(Writes::All)),
                agent: OnceLock::new(),
                rt,
            }),
        }
    }

    /// The workspace calls that act in one use, where its request says none (the token's person's first, else).
    pub fn with_workspace(self, id: &str) -> Client {
        *self.inner.workspace.lock().unwrap() = Some(id.to_string());
        self
    }

    /// Holds this client to `writes` (guard.rs): with [`Writes::None`] only the named reads go out, with a thread only
    /// they and that thread's own writes. It can only tighten what it had (the stricter wins); the process's lock
    /// ([`lock_process`]) holds it as well.
    pub fn with_writes(self, writes: Writes) -> Client {
        {
            let mut w = self.inner.writes.lock().unwrap();
            *w = guard::stricter(&w, &writes);
        }
        self
    }

    /// What this client may write now: its own and the process's, the stricter.
    pub fn writes(&self) -> Writes {
        self.inner.effective_writes()
    }

    /// One /v1 call by its method's name (`"ListThreads"`, or `"ThreadService.ListThreads"`): `req` is checked against
    /// its message and goes to its route; core's answer is read as `Resp` (what a later core added is skipped). A
    /// call that couldn't connect is tried again, a read also after a 5xx; a write that was sent is never sent twice.
    pub async fn call<Req, Resp>(&self, method: &str, req: &Req) -> Result<Resp, Error>
    where
        Req: Serialize + ?Sized,
        Resp: DeserializeOwned,
    {
        self.call_for(method, req, For::Nothing).await
    }

    /// [`Client::call`] for a write whose request doesn't say where it lands (guard.rs): a reply's file made of its
    /// uploads ([`For::Thread`]), a note on a file ([`For::File`]). Held to one thread, the client sends it only when
    /// that's the thread.
    pub async fn call_for<Req, Resp>(&self, method: &str, req: &Req, what: For) -> Result<Resp, Error>
    where
        Req: Serialize + ?Sized,
        Resp: DeserializeOwned,
    {
        let req = serde_json::to_value(req).map_err(|e| Error::Request(format!("{method}: {e}")))?;
        let (inner, name) = (self.inner.clone(), method.to_string());
        let out = self
            .inner
            .rt
            .spawn_blocking(move || http::call_for(&inner, &name, req, &what))
            .await
            .map_err(|e| Error::Request(format!("{method}: {e}")))??;
        serde_json::from_value(out).map_err(|e| Error::Decode(format!("{method}: {e}")))
    }

    /// Core's events after `since` (an event's id; none: from now), as they happen. It keeps its connection by itself:
    /// when it drops, it reconnects after the last event it gave. An item that is an error (a [`Error::Gap`] says it
    /// was too far behind: reload, the stream goes on from there) doesn't end it; a refusal ([`Error::Refused`]) does.
    pub fn events(
        &self,
        since: Option<String>,
    ) -> impl futures_core::Stream<Item = Result<pb::Event, Error>> + Send + 'static {
        events::follow(&self.inner, since)
    }

    /// [`Client::events`] with terminals' frames on the same connection: each `term` and `termCtl` core relays comes as
    /// a [`Heard::Frame`], in order with the events, and [`Upstream::send`] sends the app's own up it. Core relays a
    /// terminal's frames to the streams of the token that opened it (docs/dev/stream.md, "Terminals on the stream").
    /// A pane's `pane` and `paneCtl` come the same way (core sends them to every app of the pane's person).
    pub fn stream(
        &self,
        since: Option<String>,
    ) -> (impl futures_core::Stream<Item = Result<Heard, Error>> + Send + 'static, Upstream) {
        events::stream(&self.inner, since)
    }
}
