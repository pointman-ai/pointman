//! Events: what to subscribe to, what comes back, and a subscription that survives herdr going
//! away.
//!
//! A subscription is its own connection: `events.subscribe` is answered with
//! `subscription_started` and then events, one per line, until the connection closes. herdr
//! closes it without a word when it stops or hands off to a new server (a live handoff drops every
//! subscription, wait and in-flight request), and with an `events_lost` error (herdr 0.9.3+) when
//! a subscriber falls behind. Either way the cache is stale: [`EventStream`] ends with
//! [`Notice::Disconnected`], and [`Watch`] then reconnects, checks the protocol again,
//! resubscribes and says [`Notice::Subscribed`], the cue to reread `session.snapshot`.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::net::UnixStream;
use tracing::{debug, warn};

use crate::error::{Error, ErrorBody, Result};
use crate::frame::{EventFrame, Frame, FrameReader};
use crate::types::{
    AgentStatus, OutputMatch, PaneInfo, PaneReadResult, PaneScrollInfo, ReadSource, TabInfo, WorkspaceInfo,
};
use crate::Client;

// ---------------------------------------------------------------------------------------------
// Subscribing

/// One entry of `events.subscribe`. Lifecycle entries take every event of their kind; the three
/// per-pane ones need a pane id. herdr rejects the whole request (and closes the connection) if
/// any pane doesn't exist.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum Subscription {
    #[serde(rename = "workspace.created")]
    WorkspaceCreated,
    #[serde(rename = "workspace.updated")]
    WorkspaceUpdated,
    #[serde(rename = "workspace.metadata_updated")]
    WorkspaceMetadataUpdated,
    #[serde(rename = "workspace.renamed")]
    WorkspaceRenamed,
    #[serde(rename = "workspace.moved")]
    WorkspaceMoved,
    #[serde(rename = "workspace.reordered")]
    WorkspaceReordered,
    #[serde(rename = "workspace.closed")]
    WorkspaceClosed,
    #[serde(rename = "workspace.focused")]
    WorkspaceFocused,
    #[serde(rename = "worktree.created")]
    WorktreeCreated,
    #[serde(rename = "worktree.opened")]
    WorktreeOpened,
    #[serde(rename = "worktree.removed")]
    WorktreeRemoved,
    #[serde(rename = "tab.created")]
    TabCreated,
    #[serde(rename = "tab.closed")]
    TabClosed,
    #[serde(rename = "tab.focused")]
    TabFocused,
    #[serde(rename = "tab.renamed")]
    TabRenamed,
    #[serde(rename = "tab.moved")]
    TabMoved,
    #[serde(rename = "pane.created")]
    PaneCreated,
    #[serde(rename = "pane.closed")]
    PaneClosed,
    #[serde(rename = "pane.updated")]
    PaneUpdated,
    #[serde(rename = "pane.focused")]
    PaneFocused,
    #[serde(rename = "pane.moved")]
    PaneMoved,
    #[serde(rename = "pane.exited")]
    PaneExited,
    #[serde(rename = "pane.agent_detected")]
    PaneAgentDetected,
    #[serde(rename = "layout.updated")]
    LayoutUpdated,
    /// Fires when the pane's output matches (once per subscription, as seen on 0.9.0).
    #[serde(rename = "pane.output_matched")]
    PaneOutputMatched {
        pane_id: String,
        source: ReadSource,
        #[serde(rename = "match")]
        matcher: OutputMatch,
        #[serde(skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        strip_ansi: Option<bool>,
    },
    /// One pane's agent state changes, optionally only to one state.
    #[serde(rename = "pane.agent_status_changed")]
    PaneAgentStatusChanged {
        pane_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent_status: Option<AgentStatus>,
    },
    #[serde(rename = "pane.scroll_changed")]
    PaneScrollChanged { pane_id: String },
}

impl Subscription {
    /// What the node watches to keep its view of herdr: workspaces, tabs and panes coming and
    /// going, pane updates (agent labels, session ids, titles) and agents detected or released.
    /// Agent state per pane needs [`Subscription::PaneAgentStatusChanged`] for each pane.
    pub fn lifecycle() -> Vec<Subscription> {
        vec![
            Subscription::WorkspaceCreated,
            Subscription::WorkspaceUpdated,
            Subscription::WorkspaceRenamed,
            Subscription::WorkspaceClosed,
            Subscription::TabCreated,
            Subscription::TabRenamed,
            Subscription::TabClosed,
            Subscription::PaneCreated,
            Subscription::PaneUpdated,
            Subscription::PaneMoved,
            Subscription::PaneExited,
            Subscription::PaneClosed,
            Subscription::PaneAgentDetected,
        ]
    }
}

// ---------------------------------------------------------------------------------------------
// Events

/// An event, typed for the ones the node uses; anything else (or a known one whose data doesn't
/// parse, from a newer herdr) is `Other` with its raw frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    WorkspaceCreated(WorkspaceInfo),
    WorkspaceUpdated(WorkspaceInfo),
    WorkspaceClosed {
        workspace_id: String,
        workspace: Option<WorkspaceInfo>,
    },
    WorkspaceRenamed {
        workspace_id: String,
        label: String,
    },
    WorkspaceFocused {
        workspace_id: String,
    },
    TabCreated(TabInfo),
    TabClosed {
        tab_id: String,
        workspace_id: String,
    },
    TabRenamed {
        tab_id: String,
        workspace_id: String,
        label: String,
    },
    TabFocused {
        tab_id: String,
        workspace_id: String,
    },
    PaneCreated(PaneInfo),
    /// Also how a stored agent session id shows up (`pane.agent_session`).
    PaneUpdated(PaneInfo),
    PaneClosed {
        pane_id: String,
        workspace_id: String,
    },
    /// The pane's process exited; herdr removes the pane (no `pane_closed` follows, seen on 0.9.0).
    PaneExited {
        pane_id: String,
        workspace_id: String,
    },
    PaneFocused {
        pane_id: String,
        workspace_id: String,
    },
    PaneMoved(PaneMoved),
    PaneAgentDetected(AgentDetected),
    /// From a `pane.agent_status_changed` subscription (and in `events.wait`'s answer, where it's
    /// named `pane_agent_status_changed`).
    PaneAgentStatusChanged(AgentStatusChanged),
    PaneOutputMatched(OutputMatchedEvent),
    PaneScrollChanged {
        pane_id: String,
        workspace_id: String,
        scroll: PaneScrollInfo,
    },
    /// A tab's layout (`PaneLayoutSnapshot`), not modelled.
    LayoutUpdated(Value),
    Other(EventFrame),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PaneMoved {
    pub previous_pane_id: String,
    pub previous_workspace_id: String,
    pub previous_tab_id: String,
    pub pane: PaneInfo,
    #[serde(flatten)]
    pub extra: crate::types::Extra,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentDetected {
    pub pane_id: String,
    pub workspace_id: String,
    /// None when the agent was released.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub final_status: Option<AgentStatus>,
    #[serde(default)]
    pub released: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AgentStatusChanged {
    pub pane_id: String,
    pub workspace_id: String,
    pub agent_status: AgentStatus,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub display_agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub state_labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct OutputMatchedEvent {
    pub pane_id: String,
    pub matched_line: String,
    pub read: PaneReadResult,
}

impl Event {
    /// Type a frame. Lifecycle names (`pane_created`) and dotted subscription names
    /// (`pane.agent_status_changed`) both map here.
    pub fn from_frame(frame: EventFrame) -> Event {
        match Event::typed(&frame) {
            Ok(Some(event)) => event,
            Ok(None) => Event::Other(frame),
            Err(e) => {
                warn!(event = %frame.event, error = %e, "herdr event didn't parse; passing it on raw");
                Event::Other(frame)
            }
        }
    }

    fn typed(frame: &EventFrame) -> Result<Option<Event>, serde_json::Error> {
        #[derive(Deserialize)]
        struct Ws {
            workspace: WorkspaceInfo,
        }
        #[derive(Deserialize)]
        struct WsClosed {
            workspace_id: String,
            #[serde(default)]
            workspace: Option<WorkspaceInfo>,
        }
        #[derive(Deserialize)]
        struct WsId {
            workspace_id: String,
            #[serde(default)]
            label: String,
        }
        #[derive(Deserialize)]
        struct Tab {
            tab: TabInfo,
        }
        #[derive(Deserialize)]
        struct TabId {
            tab_id: String,
            workspace_id: String,
            #[serde(default)]
            label: String,
        }
        #[derive(Deserialize)]
        struct Pane {
            pane: PaneInfo,
        }
        #[derive(Deserialize)]
        struct PaneId {
            pane_id: String,
            workspace_id: String,
        }
        #[derive(Deserialize)]
        struct Scroll {
            pane_id: String,
            workspace_id: String,
            scroll: PaneScrollInfo,
        }
        #[derive(Deserialize)]
        struct Layout {
            layout: Value,
        }
        fn de<T: serde::de::DeserializeOwned>(data: &Value) -> Result<T, serde_json::Error> {
            T::deserialize(data)
        }
        let d = &frame.data;
        let name = frame.event.replace('.', "_");
        Ok(Some(match name.as_str() {
            "workspace_created" => Event::WorkspaceCreated(de::<Ws>(d)?.workspace),
            "workspace_updated" => Event::WorkspaceUpdated(de::<Ws>(d)?.workspace),
            "workspace_closed" => {
                let w: WsClosed = de(d)?;
                Event::WorkspaceClosed { workspace_id: w.workspace_id, workspace: w.workspace }
            }
            "workspace_renamed" => {
                let w: WsId = de(d)?;
                Event::WorkspaceRenamed { workspace_id: w.workspace_id, label: w.label }
            }
            "workspace_focused" => Event::WorkspaceFocused { workspace_id: de::<WsId>(d)?.workspace_id },
            "tab_created" => Event::TabCreated(de::<Tab>(d)?.tab),
            "tab_closed" => {
                let t: TabId = de(d)?;
                Event::TabClosed { tab_id: t.tab_id, workspace_id: t.workspace_id }
            }
            "tab_renamed" => {
                let t: TabId = de(d)?;
                Event::TabRenamed { tab_id: t.tab_id, workspace_id: t.workspace_id, label: t.label }
            }
            "tab_focused" => {
                let t: TabId = de(d)?;
                Event::TabFocused { tab_id: t.tab_id, workspace_id: t.workspace_id }
            }
            "pane_created" => Event::PaneCreated(de::<Pane>(d)?.pane),
            "pane_updated" => Event::PaneUpdated(de::<Pane>(d)?.pane),
            "pane_closed" => {
                let p: PaneId = de(d)?;
                Event::PaneClosed { pane_id: p.pane_id, workspace_id: p.workspace_id }
            }
            "pane_exited" => {
                let p: PaneId = de(d)?;
                Event::PaneExited { pane_id: p.pane_id, workspace_id: p.workspace_id }
            }
            "pane_focused" => {
                let p: PaneId = de(d)?;
                Event::PaneFocused { pane_id: p.pane_id, workspace_id: p.workspace_id }
            }
            "pane_moved" => Event::PaneMoved(de(d)?),
            "pane_agent_detected" => Event::PaneAgentDetected(de(d)?),
            "pane_agent_status_changed" => Event::PaneAgentStatusChanged(de(d)?),
            "pane_output_matched" => Event::PaneOutputMatched(de(d)?),
            "pane_scroll_changed" => {
                let s: Scroll = de(d)?;
                Event::PaneScrollChanged { pane_id: s.pane_id, workspace_id: s.workspace_id, scroll: s.scroll }
            }
            "layout_updated" => Event::LayoutUpdated(de::<Layout>(d)?.layout),
            _ => return Ok(None),
        }))
    }

    /// The pane an event is about, if it's about one.
    pub fn pane_id(&self) -> Option<&str> {
        match self {
            Event::PaneCreated(p) | Event::PaneUpdated(p) => Some(&p.pane_id),
            Event::PaneClosed { pane_id, .. }
            | Event::PaneExited { pane_id, .. }
            | Event::PaneFocused { pane_id, .. }
            | Event::PaneScrollChanged { pane_id, .. } => Some(pane_id),
            Event::PaneMoved(m) => Some(&m.pane.pane_id),
            Event::PaneAgentDetected(a) => Some(&a.pane_id),
            Event::PaneAgentStatusChanged(a) => Some(&a.pane_id),
            Event::PaneOutputMatched(o) => Some(&o.pane_id),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Streams

/// What a subscription yields.
// Most notices are events; boxing them to shrink the rare others isn't worth an allocation each.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    /// ([`Watch`] only.) Subscribed, at the start or again after a drop. Events from before this
    /// are lost: reread `session.snapshot` now, and treat later events as changes to it.
    Subscribed {
        server: crate::types::Pong,
        resubscribed: bool,
    },
    Event(Event),
    /// The subscription ended. From an [`EventStream`] this is the last notice; a [`Watch`]
    /// reconnects after it.
    Disconnected(Disconnect),
}

/// Why a subscription ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Disconnect {
    /// herdr closed the connection: it stopped, restarted or handed off to a new server.
    Closed,
    /// herdr dropped this subscriber for falling behind (`events_lost`); other events were missed.
    EventsLost(ErrorBody),
    /// herdr sent another error on the subscription (or, from a [`Watch`], refused to resubscribe).
    Error(ErrorBody),
    /// The socket failed, or herdr sent something unreadable.
    Failed(String),
    /// ([`Watch`] only.) The server that came back speaks another protocol or is too old. The
    /// watch keeps trying every 2 s, and says this (or a refusal, as `Error`) once per run of
    /// failures.
    Incompatible(String),
}

/// One subscription on its own connection. `next` is cancel-safe.
pub struct EventStream {
    reader: Option<FrameReader<UnixStream>>,
    id: String,
}

impl std::fmt::Debug for EventStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventStream").field("id", &self.id).field("open", &self.reader.is_some()).finish()
    }
}

impl EventStream {
    pub(crate) async fn open(client: &Client, subscriptions: &[Subscription]) -> Result<EventStream> {
        #[derive(Serialize)]
        struct Params<'a> {
            subscriptions: &'a [Subscription],
        }
        let id = client.next_id();
        let stream = client.send_request(&id, "events.subscribe", &Params { subscriptions }).await?;
        let mut reader = FrameReader::new(stream);
        match reader.next_frame().await? {
            Some(Frame::Response { id: rid, result }) if rid == id => {
                let ty = result.get("type").and_then(Value::as_str).unwrap_or_default();
                if ty != "subscription_started" {
                    return Err(Error::Protocol(format!("events.subscribe answered {ty:?}, not subscription_started")));
                }
            }
            Some(Frame::Response { id: rid, .. }) => {
                return Err(Error::Protocol(format!("answer for {rid:?} on request {id:?}")));
            }
            Some(Frame::Error { id: rid, error }) if rid == id || rid.is_empty() => {
                return Err(Error::Server {
                    method: "events.subscribe".into(),
                    code: error.code,
                    message: error.message,
                })
            }
            Some(Frame::Error { id: rid, .. }) => {
                return Err(Error::Protocol(format!("error for {rid:?} on request {id:?}")));
            }
            Some(Frame::Event(f)) => {
                return Err(Error::Protocol(format!("event {} before subscription_started", f.event)));
            }
            None => return Err(Error::Disconnected { method: "events.subscribe".into() }),
        }
        debug!(%id, n = subscriptions.len(), "herdr subscription started");
        Ok(EventStream { reader: Some(reader), id })
    }

    /// The next event, then one `Disconnected`, then `None`.
    pub async fn next(&mut self) -> Option<Notice> {
        let reader = self.reader.as_mut()?;
        let notice = loop {
            match reader.next_frame().await {
                Ok(Some(Frame::Event(frame))) => return Some(Notice::Event(Event::from_frame(frame))),
                Ok(Some(Frame::Error { error, .. })) if error.code == "events_lost" => {
                    break Notice::Disconnected(Disconnect::EventsLost(error))
                }
                Ok(Some(Frame::Error { error, .. })) => break Notice::Disconnected(Disconnect::Error(error)),
                Ok(Some(Frame::Response { id, result })) => {
                    // Nothing else should come back on a subscription; don't guess what it means.
                    warn!(%id, sub = %self.id, ?result, "herdr sent a response on a subscription; ignoring it");
                }
                Ok(None) => break Notice::Disconnected(Disconnect::Closed),
                Err(e) => break Notice::Disconnected(Disconnect::Failed(e.to_string())),
            }
        };
        self.reader = None;
        Some(notice)
    }
}

/// A subscription that reconnects. The first notice is `Subscribed` (once herdr answers); after
/// a `Disconnected` it reconnects with backoff (50 ms doubling to 2 s), checks the protocol again
/// and says `Subscribed` again. `next` never returns `None`; drop the watch to stop. Cancel-safe
/// (a reconnect in progress starts over).
///
/// Give it lifecycle subscriptions: herdr refuses a whole subscription naming a pane that no
/// longer exists (after a restart pane ids can change), and the watch would then only retry.
/// Subscribe to per-pane events separately, after reading the snapshot.
pub struct Watch {
    client: Client,
    subscriptions: Vec<Subscription>,
    stream: Option<EventStream>,
    subscribed_before: bool,
    backoff: Duration,
    said_refused: bool,
}

/// First retry after a drop, and the longest wait between retries.
const BACKOFF_MIN: Duration = Duration::from_millis(50);
const BACKOFF_MAX: Duration = Duration::from_secs(2);

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("client", &self.client)
            .field("subscriptions", &self.subscriptions.len())
            .field("connected", &self.stream.is_some())
            .finish()
    }
}

impl Watch {
    pub(crate) fn new(client: Client, subscriptions: Vec<Subscription>) -> Watch {
        Watch {
            client,
            subscriptions,
            stream: None,
            subscribed_before: false,
            backoff: Duration::ZERO,
            said_refused: false,
        }
    }

    pub async fn next(&mut self) -> Notice {
        loop {
            if let Some(stream) = self.stream.as_mut() {
                match stream.next().await {
                    Some(Notice::Disconnected(why)) => {
                        self.stream = None;
                        self.backoff = BACKOFF_MIN;
                        return Notice::Disconnected(why);
                    }
                    Some(notice) => return notice,
                    None => self.stream = None,
                }
            }
            if !self.backoff.is_zero() {
                tokio::time::sleep(self.backoff).await;
            }
            match self.resubscribe().await {
                Ok(server) => {
                    let resubscribed = self.subscribed_before;
                    self.subscribed_before = true;
                    self.backoff = Duration::ZERO;
                    self.said_refused = false;
                    return Notice::Subscribed { server, resubscribed };
                }
                Err(e @ Error::Incompatible { .. }) => {
                    self.backoff = BACKOFF_MAX;
                    if !self.said_refused {
                        self.said_refused = true;
                        return Notice::Disconnected(Disconnect::Incompatible(e.to_string()));
                    }
                }
                // herdr refused the subscription itself, e.g. a pane in it is gone after a restart.
                Err(Error::Server { code, message, .. }) => {
                    self.backoff = BACKOFF_MAX;
                    if !self.said_refused {
                        self.said_refused = true;
                        return Notice::Disconnected(Disconnect::Error(ErrorBody { code, message }));
                    }
                }
                Err(e) => {
                    debug!(error = %e, "herdr watch: not back yet");
                    self.backoff = (self.backoff * 2).clamp(BACKOFF_MIN, BACKOFF_MAX);
                }
            }
        }
    }

    async fn resubscribe(&mut self) -> Result<crate::types::Pong> {
        let server = self.client.ping().await?;
        self.client.check_compatible(&server)?;
        self.stream = Some(EventStream::open(&self.client, &self.subscriptions).await?);
        Ok(server)
    }
}
