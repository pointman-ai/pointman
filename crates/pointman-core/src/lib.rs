//! Core's /v1 calls in Rust (MB-1017), beside the Python core on the same Postgres: each call keeps Python's path
//! (doors), its JSON (protobuf's standard JSON through pointman-types), its sign-in and its errors, so Caddy can send it
//! to either core. `CALLS` is what this core answers; everything else stays Python's.

// an error is the rare path, and its body is built once: not worth a box on every Result
#![allow(clippy::result_large_err)]

pub mod agents;
pub mod approvals;
pub mod at_work;
pub mod attention;
pub mod auditlog;
pub mod auth;
pub mod bucket;
pub mod channels;
pub mod chanwrites;
pub mod config;
pub mod decisions;
pub mod devices;
pub mod docs;
pub mod engage;
pub mod error;
pub mod event_nodes;
pub mod events;
pub mod extensions;
pub mod feed;
pub mod files;
pub mod groups;
pub mod health;
pub mod init;
pub mod item_writes;
pub mod item_edits;
pub mod items;
pub mod jobs;
pub mod launch;
pub mod linked;
pub mod local;
pub mod machines;
pub mod me;
pub mod members;
pub mod moves;
pub mod panes;
pub mod post_reads;
pub mod post_create;
pub mod post_display;
pub mod post_edits;
pub mod post_extras;
pub mod post_thread;
pub mod post_words;
pub mod post_writes;
pub mod posts;
pub mod projects;
pub mod pushes;
pub mod py;
mod python;
pub mod readstate;
pub mod refs;
pub mod text_refs;
pub mod runs;
mod schema;
pub mod status;
pub mod stream;
pub mod tasks;
pub mod themes;
pub mod timing;
pub mod today;
pub mod traces;
pub mod usage;
pub mod workspace;
pub mod workspaces;

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, on, MethodFilter};
use axum::Router;
use buffa_descriptor::{FieldDescriptor, FieldKind, ScalarType, SingularKind};
use serde_json::{json, Map, Value};

use auth::{Buckets, Principal};
use error::ApiError;
use workspace::Workspace;

type Answer = Pin<Box<dyn Future<Output = Result<Value, ApiError>> + Send>>;
type Handler = fn(Call, Value) -> Answer;

/// What this core answers, by service and method; Caddy sends only these to it (the hosted edge's rust-calls).
const CALLS: &[(&str, &str, Handler)] = &[
    ("ConfigService", "GetConfig", |c, r| Box::pin(config::get_config(c, r))),
    ("ConfigService", "UpdateConfig", |c, r| Box::pin(config::update_config(c, r))),
    ("ThemeService", "ListThemes", |c, r| Box::pin(themes::list_themes(c, r))),
    ("ThemeService", "UpdateTheme", |c, r| Box::pin(themes::update_theme(c, r))),
    ("ThemeService", "DeleteTheme", |c, r| Box::pin(themes::delete_theme(c, r))),
    ("JobService", "ListJobs", |c, r| Box::pin(jobs::list_jobs(c, r))),
    ("JobService", "GetJob", |c, r| Box::pin(jobs::get_job(c, r))),
    ("JobService", "CreateJob", |c, r| Box::pin(jobs::create_job(c, r))),
    ("JobService", "CancelJob", |c, r| Box::pin(jobs::cancel_job(c, r))),
    ("MachineService", "ListMachines", |c, r| Box::pin(machines::list_machines(c, r))),
    ("MachineService", "ApproveMachine", |c, r| Box::pin(machines::approve_machine(c, r))),
    ("MachineService", "RejectMachine", |c, r| Box::pin(machines::reject_machine(c, r))),
    ("HealthService", "ListHealth", |c, r| Box::pin(health::list_health(c, r))),
    ("HealthService", "FixHealth", |c, r| Box::pin(health::fix_health(c, r))),
    ("HealthService", "CheckHealth", |c, r| Box::pin(health::check_health(c, r))),
    // MemberService (members.rs) and GroupService (groups.rs)
    ("MemberService", "ListMembers", |c, r| Box::pin(members::list_members(c, r))),
    ("MemberService", "GetMember", |c, r| Box::pin(members::get_member(c, r))),
    ("MemberService", "UpdateMember", |c, r| Box::pin(members::update_member(c, r))),
    ("MemberService", "CreateMember", |c, r| Box::pin(members::create_member(c, r))),
    ("GroupService", "ListGroups", |c, r| Box::pin(groups::list_groups(c, r))),
    ("GroupService", "CreateGroup", |c, r| Box::pin(groups::create_group(c, r))),
    ("GroupService", "UpdateGroup", |c, r| Box::pin(groups::update_group(c, r))),
    ("GroupService", "DeleteGroup", |c, r| Box::pin(groups::delete_group(c, r))),
    // MeService (me.rs)
    ("MeService", "GetMe", |c, r| Box::pin(me::get_me(c, r))),
    ("MeService", "UpdateMe", |c, r| Box::pin(me::update_me(c, r))),
    ("MeService", "DeleteAvatar", |c, r| Box::pin(me::delete_avatar(c, r))),
    ("MeService", "GetMyProgress", |c, r| Box::pin(me::get_my_progress(c, r))),
    ("MeService", "CreatePushToken", |c, r| Box::pin(me::create_push_token(c, r))),
    ("MeService", "CreatePairing", |c, r| Box::pin(me::create_pairing(c, r))),
    // AtWorkService (at_work.rs)
    ("AtWorkService", "ListAtWork", |c, r| Box::pin(at_work::list_at_work(c, r))),
    ("AtWorkService", "GetAtWork", |c, r| Box::pin(at_work::get_at_work(c, r))),
    // WorkspaceService, DocService, EngagementService, DeviceService and AppService (workspaces.rs, docs.rs,
    // engage.rs, devices.rs)
    ("WorkspaceService", "ListWorkspaces", |c, r| Box::pin(workspaces::list_workspaces(c, r))),
    ("WorkspaceService", "GetWorkspace", |c, r| Box::pin(workspaces::get_workspace(c, r))),
    ("WorkspaceService", "UpdateWorkspace", |c, r| Box::pin(workspaces::update_workspace(c, r))),
    ("WorkspaceService", "GetWorkspaceStatus", |c, r| Box::pin(workspaces::get_workspace_status(c, r))),
    ("DocService", "ListDocs", |c, r| Box::pin(docs::list_docs(c, r))),
    ("DocService", "PublishDocs", |c, r| Box::pin(docs::publish_docs(c, r))),
    ("EngagementService", "CreateEngagement", |c, r| Box::pin(engage::create_engagement(c, r))),
    ("EngagementService", "CloseEngagement", |c, r| Box::pin(engage::close_engagement(c, r))),
    ("DeviceService", "ListDevices", |c, r| Box::pin(devices::list_devices(c, r))),
    ("DeviceService", "CreateDevice", |c, r| Box::pin(devices::create_device(c, r))),
    ("DeviceService", "UpdateDevice", |c, r| Box::pin(devices::update_device(c, r))),
    ("DeviceService", "DeleteDevice", |c, r| Box::pin(devices::delete_device(c, r))),
    ("DeviceService", "JoinDevice", |c, r| Box::pin(devices::join_device(c, r))),
    ("DeviceService", "LeaveDevice", |c, r| Box::pin(devices::leave_device(c, r))),
    ("AppService", "ListApps", |c, r| Box::pin(devices::list_apps(c, r))),
    ("AppService", "DeleteApp", |c, r| Box::pin(devices::delete_app(c, r))),
    // TraceService's run events (traces.rs), TimingService, TelemetryLayoutService and TelemetryEventService
    // (usage.rs), AuditEventService (auditlog.rs)
    ("TraceService", "ListRunEvents", |c, r| Box::pin(traces::list_run_events(c, r))),
    ("TraceService", "AppendRunEvents", |c, r| Box::pin(traces::append_run_events(c, r))),
    ("TraceService", "AttachRunLog", |c, r| Box::pin(traces::attach_run_log(c, r))),
    ("TimingService", "RecordTimings", |c, r| Box::pin(usage::record_timings(c, r))),
    ("TelemetryLayoutService", "UpdateTelemetryLayout", |c, r| Box::pin(usage::update_telemetry_layout(c, r))),
    ("TelemetryEventService", "ListTelemetryEvents", |c, r| Box::pin(usage::list_telemetry_events(c, r))),
    ("AuditEventService", "ListAuditEvents", |c, r| Box::pin(auditlog::list_audit_events(c, r))),
    // batch 3: reads
    ("AgentService", "ListAgents", |c, r| Box::pin(agents::list_agents(c, r))),
    ("PaneLayoutService", "GetPaneLayout", |c, r| Box::pin(panes::get_pane_layout(c, r))),
    ("PaneService", "ListPanes", |c, r| Box::pin(panes::list_panes(c, r))),
    ("ProjectService", "ListProjects", |c, r| Box::pin(projects::list_projects(c, r))),
    // batch 3: work
    ("RunService", "ListRuns", |c, r| Box::pin(runs::list_runs(c, r))),
    ("ChannelService", "ListChannels", |c, r| Box::pin(channels::list_channels(c, r))),
    ("TaskService", "ListTasks", |c, r| Box::pin(tasks::list_tasks(c, r))),
    // batch C3: tasks, epics and moves (tasks.rs, moves.rs)
    ("TaskService", "GetTask", |c, r| Box::pin(tasks::get_task(c, r))),
    ("EpicService", "ListEpics", |c, r| Box::pin(tasks::list_epics(c, r))),
    ("EpicService", "GetEpic", |c, r| Box::pin(tasks::get_epic(c, r))),
    ("MoveService", "ListMoves", |c, r| Box::pin(moves::list_moves(c, r))),
    // batch C3 writes W1: rank, delete, move and discuss (item_writes.rs)
    ("TaskService", "RankTask", |c, r| Box::pin(item_writes::rank_task(c, r))),
    ("EpicService", "RankEpic", |c, r| Box::pin(item_writes::rank_epic(c, r))),
    ("TaskService", "DeleteTask", |c, r| Box::pin(item_writes::delete_task(c, r))),
    ("EpicService", "DeleteEpic", |c, r| Box::pin(item_writes::delete_epic(c, r))),
    ("TaskService", "MoveTask", |c, r| Box::pin(item_writes::move_task(c, r))),
    ("EpicService", "MoveEpic", |c, r| Box::pin(item_writes::move_epic(c, r))),
    ("TaskService", "DiscussTask", |c, r| Box::pin(item_writes::discuss_task(c, r))),
    ("EpicService", "DiscussEpic", |c, r| Box::pin(item_writes::discuss_epic(c, r))),
    // batch C3 writes W2: create and update (item_edits.rs)
    ("TaskService", "CreateTask", |c, r| Box::pin(item_edits::create_task(c, r))),
    ("EpicService", "CreateEpic", |c, r| Box::pin(item_edits::create_epic(c, r))),
    ("TaskService", "UpdateTask", |c, r| Box::pin(item_edits::update_task(c, r))),
    ("EpicService", "UpdateEpic", |c, r| Box::pin(item_edits::update_epic(c, r))),
    // batch C3 writes W3: transitions and their undo (item_writes.rs)
    ("TaskService", "TransitionTask", |c, r| Box::pin(item_writes::transition_task(c, r))),
    ("EpicService", "TransitionEpic", |c, r| Box::pin(item_writes::transition_epic(c, r))),
    ("MoveService", "UndoMove", |c, r| Box::pin(item_writes::undo_move(c, r))),
    ("TodayService", "GetToday", |c, r| Box::pin(today::get_today(c, r))),
    // batch 3: attention (attention.rs, posts.rs)
    ("InboxService", "ListInbox", |c, r| Box::pin(attention::list_inbox(c, r))),
    ("NeedsYouService", "ListNeedsYou", |c, r| Box::pin(attention::list_needs_you(c, r))),
    ("NeedsYouService", "ListAsked", |c, r| Box::pin(attention::list_asked(c, r))),
    // batch 4: the apps' polled calls (attention.rs)
    ("NeedsYouService", "ListNeedRecords", |c, r| Box::pin(attention::list_need_records(c, r))),
    ("FollowService", "ListFollows", |c, r| Box::pin(attention::list_follows(c, r))),
    // batch C2b: the channel writes, BrowseChannels and OpenDm (chanwrites.rs)
    ("ChannelService", "BrowseChannels", |c, r| Box::pin(chanwrites::browse_channels(c, r))),
    ("ChannelService", "CreateChannel", |c, r| Box::pin(chanwrites::create_channel(c, r))),
    ("ChannelService", "UpdateChannel", |c, r| Box::pin(chanwrites::update_channel(c, r))),
    ("ChannelService", "ArchiveChannel", |c, r| Box::pin(chanwrites::archive_channel(c, r))),
    ("ChannelService", "RestoreChannel", |c, r| Box::pin(chanwrites::restore_channel(c, r))),
    ("ChannelService", "JoinChannel", |c, r| Box::pin(chanwrites::join_channel(c, r))),
    ("ChannelService", "LeaveChannel", |c, r| Box::pin(chanwrites::leave_channel(c, r))),
    ("ChannelService", "MoveChannel", |c, r| Box::pin(chanwrites::move_channel(c, r))),
    ("DmService", "OpenDm", |c, r| Box::pin(chanwrites::open_dm(c, r))),
    // batch C2a: a channel's and a thread's reads (channels.rs, status.rs) and read states (readstate.rs)
    ("ThreadService", "GetThread", |c, r| Box::pin(channels::get_thread(c, r))),
    ("ChannelService", "GetChannel", |c, r| Box::pin(channels::get_channel(c, r))),
    ("ChannelService", "ListChannelMembers", |c, r| Box::pin(channels::list_channel_members(c, r))),
    ("ChannelPinService", "ListChannelPins", |c, r| Box::pin(channels::list_channel_pins(c, r))),
    ("ChannelFileService", "ListChannelFiles", |c, r| Box::pin(channels::list_channel_files(c, r))),
    ("InboxService", "ListUnreadMentions", |c, r| Box::pin(readstate::list_unread_mentions(c, r))),
    ("ReadStateService", "UpdateInboxReadState", |c, r| Box::pin(readstate::update_inbox_read_state(c, r))),
    ("ReadStateService", "UpdateThreadReadState", |c, r| Box::pin(readstate::update_thread_read_state(c, r))),
    ("ReadStateService", "UpdateChannelReadState", |c, r| Box::pin(readstate::update_channel_read_state(c, r))),
    // LaunchService (launch.rs): its parts by their calls above, the rest from Python's core
    // batch C1-a: posts' reads (post_reads.rs)
    ("PostService", "GetPost", |c, r| Box::pin(post_reads::get_post(c, r))),
    ("PostService", "ListPosts", |c, r| Box::pin(post_reads::list_posts(c, r))),
    ("PostPinService", "ListPostPins", |c, r| Box::pin(post_reads::list_post_pins(c, r))),
    // batch C1-b: posts' small writes (post_writes.rs)
    ("ReactionService", "CreateReaction", |c, r| Box::pin(post_writes::create_reaction(c, r))),
    ("ReactionService", "DeleteReaction", |c, r| Box::pin(post_writes::delete_reaction(c, r))),
    ("PostService", "PinPost", |c, r| Box::pin(post_writes::pin_post(c, r))),
    ("PostService", "UnpinPost", |c, r| Box::pin(post_writes::unpin_post(c, r))),
    ("PostService", "DeletePost", |c, r| Box::pin(post_writes::delete_post(c, r))),
    ("PostService", "LinkPost", |c, r| Box::pin(post_writes::link_post(c, r))),
    ("PostService", "UnlinkPost", |c, r| Box::pin(post_writes::unlink_post(c, r))),
    // batch C1-c: a post of words and files (post_create.rs)
    ("PostService", "CreatePost", |c, r| Box::pin(post_create::create_post(c, r))),
    ("PostService", "UpdatePost", |c, r| Box::pin(post_edits::update_post(c, r))),
    ("BlockService", "CreateBlock", |c, r| Box::pin(post_edits::create_block(c, r))),
    ("BlockService", "UpdateBlock", |c, r| Box::pin(post_edits::update_block(c, r))),
    ("BlockService", "DeleteBlock", |c, r| Box::pin(post_edits::delete_block(c, r))),
    ("BlockService", "MoveBlock", |c, r| Box::pin(post_edits::move_block(c, r))),
    // batch C1-f: a plain decision answered or settled (decisions.rs)
    ("DecisionService", "AnswerDecision", |c, r| Box::pin(decisions::answer_decision(c, r))),
    ("DecisionService", "SettleDecision", |c, r| Box::pin(decisions::settle_decision(c, r))),
    ("LaunchService", "GetLaunch", launch::get_launch),
    // batch 4: the apps' polled calls
    ("ApprovalService", "ListApprovals", |c, r| Box::pin(approvals::list_approvals(c, r))),
    ("EventService", "ListEvents", |c, r| Box::pin(events::list_events(c, r))),
];

/// The tables and columns the calls above read and write: checked at start, since core keeps no schema version.
const SCHEMA: &[(&str, &[&str])] = &[
    ("tokens", &["id", "name", "role", "token_hash", "last_used", "member_id", "kind"]),
    ("members", &["id", "handle", "name", "kind", "last_seen", "parent_id"]),
    ("agent_settings", &["member_id", "harness"]),
    ("devices", &["id", "member_id", "token_id", "name", "kind", "replaced_by"]),
    ("person_config", &["member_id", "version", "config", "layers", "groups", "updated_at", "updated_by"]),
    ("person_themes", &["member_id", "version", "updated_at", "updated_by"]),
    ("person_theme_files", &["member_id", "id", "toml", "updated_at"]),
    ("workspace_members", &["workspace_id", "member_id"]),
    ("audit", &["at", "workspace_id", "member_id", "token_id", "token_kind", "action", "target", "detail"]),
    // a workspace's calls (workspace.rs) and their cards (linked.rs, files.rs, extensions.rs)
    ("workspaces", &["id", "slug"]),
    ("workspace_members", &["workspace_id", "member_id", "role"]),
    ("members", &["avatar_sha", "spawned_by", "despawned_at"]),
    ("agent_settings", &["workspace_id", "behaviors", "profile"]),
    ("channels", &["id", "workspace_id", "kind", "name"]),
    ("channel_members", &["channel_id", "member_id"]),
    ("messages", &["id", "channel_id", "author_id", "body", "created_at", "deleted"]),
    ("projects", &["id", "workspace_id"]),
    ("assets", &["id", "project_id", "path", "title", "kind", "latest_version_id"]),
    ("versions", &["id", "asset_id", "number"]),
    ("files", &["id", "version_id", "role", "name", "path", "mime", "size", "width", "height", "duration", "sha256"]),
    ("message_attachments", &["asset_id", "message_id"]),
    ("machines", &["id", "name"]),
    ("machine_keys", &["machine_id", "public_key", "approved_key", "token_name", "approved_token_name"]),
    ("node_machines", &["token_id", "machine_id", "bound_at"]),
    ("agents", &["name", "last_seen", "info"]),
    ("needs_sources", &["prefix", "updated_at"]),
    ("node_streams", &["core", "token_name", "machine", "extensions", "harnesses", "since"]),
    ("calls", &["id", "workspace_id", "channel_id", "state", "end_reason", "started_at", "ended_at"]),
    ("call_members", &["call_id", "member_id", "joined_at"]),
    ("call_joined", &["id", "call_id", "member_id"]),
    ("approvals", &["id", "workspace_id", "person_id", "kind", "summary", "state", "expires_at", "ends_at"]),
    // ApprovalService (approvals.rs)
    (
        "approvals",
        &[
            "machine_id",
            "machines",
            "asked_by",
            "command",
            "routes",
            "lim",
            "created_at",
            "approved_at",
            "decided_by_device",
            "calls",
            "lasts",
            "asker",
            "setup",
            "upgrade",
            "plan",
        ],
    ),
    ("vault_items", &["id", "name", "workspace_id", "created_by", "revoked_at"]),
    ("vault_access", &["item_id", "member_id"]),
    ("secrets", &["id", "item_id", "version", "status", "expires_at"]),
    ("secret_seals", &["secret_id", "machine_id"]),
    ("extension_releases", &["id", "workspace_id", "ext", "version", "created_at", "manifest"]),
    ("extension_holds", &["workspace_id", "ext", "version"]),
    // JobService (jobs.rs)
    (
        "requests",
        &[
            "id",
            "kind",
            "params",
            "status",
            "progress",
            "message",
            "result",
            "created_by",
            "claimed_by",
            "created_at",
            "updated_at",
            "member_id",
            "machine_id",
            "workspace_id",
            "parent_id",
        ],
    ),
    ("idempotency", &["member_id", "key", "response", "created_at", "post_id"]),
    // MachineService (machines.rs) and HealthService (health.rs)
    ("machine_keys", &["updated_at", "approved_at", "approved_by"]),
    ("machine_devices", &["machine_id", "devices"]),
    ("node_health", &["workspace_id", "machine_id", "parts", "reported_at"]),
    ("routing_log", &["node", "decided_by", "created_at"]),
    ("extension_holds", &["state", "created_at"]),
    // MemberService (members.rs) and GroupService (groups.rs)
    (
        "members",
        &[
            "description",
            "session_id",
            "session_status",
            "cwd",
            "machine_id",
            "unlock_all",
            "extension",
            "shown",
            "wake",
            "created_at",
            "robot_by",
        ],
    ),
    ("workspace_members", &["joined_at"]),
    ("agent_runs", &["member_id", "status"]),
    ("groups", &["id", "workspace_id", "member_id", "name", "rank", "folded"]),
    ("group_channels", &["member_id", "channel_id", "group_id", "rank"]),
    // MeService (me.rs)
    ("members", &["description", "renamed_at", "unlock_all", "shown"]),
    ("tokens", &["created_at", "paired_at"]),
    ("workspaces", &["name", "trace_days"]),
    ("messages", &["meta"]),
    ("push_devices", &["token", "device_name", "environment", "member_id", "created_at", "topic"]),
    ("pairings", &["code_hash", "member_id", "name", "asked_by", "created_at", "expires_at", "used_at", "device"]),
    // AtWorkService (at_work.rs), and the run and item cards they name (linked.rs)
    ("members", &["session_id", "session_status", "session_seen", "created_at", "machine_id"]),
    (
        "agent_runs",
        &[
            "id",
            "member_id",
            "channel_id",
            "status",
            "activity",
            "started_at",
            "finished_at",
            "activity_at",
            "trigger_message_id",
        ],
    ),
    ("run_activity", &["run_id", "at", "activity"]),
    ("machine_sessions", &["machine_id", "session_id", "started_at"]),
    ("resident_sessions", &["machine_id", "member_id", "state", "since", "state_since", "updated_at"]),
    ("channel_presence", &["channel_id", "member_id", "seen_at", "doing"]),
    ("channels", &["item_id"]),
    ("item_moves", &["workspace_id", "item_id", "by_id", "at"]),
    ("item_runs", &["item_id", "run_id", "at"]),
    ("item_refs", &["workspace_id", "ref", "item_id"]),
    ("items", &["id", "workspace_id", "level", "kind", "ref", "slug", "title", "state", "category", "archived_at"]),
    // WorkspaceService (workspaces.rs), DocService (docs.rs), EngagementService (engage.rs), DeviceService and
    // AppService (devices.rs)
    ("notes", &["asset_id", "deleted", "resolved"]),
    ("blobs", &["sha256", "size", "held_on"]),
    (
        "docs_pages",
        &["workspace_id", "name", "title", "source", "repo", "url", "space", "sha", "commit_sha", "published_at"],
    ),
    ("channels", &["last_post_id"]),
    ("channel_members", &["last_read"]),
    ("items", &["id", "workspace_id", "ref"]),
    (
        "engagement",
        &[
            "id",
            "workspace_id",
            "member_id",
            "subject_kind",
            "subject_id",
            "source",
            "query",
            "opened_at",
            "closed_at",
            "dwell",
            "read_to_end",
            "posted",
            "had_unread",
        ],
    ),
    ("nav_votes", &["member_id", "subject_kind", "subject_id", "query_key", "which", "at"]),
    ("nav_counters", &["subject_kind", "subject_id", "query_key", "good", "bad", "updated_at"]),
    (
        "devices",
        &[
            "public_key",
            "fingerprint",
            "created_at",
            "share_panes",
            "approved_by",
            "join_signed",
            "joined_at",
            "left_at",
        ],
    ),
    ("device_removals", &["member_id", "fingerprint", "token_id", "removed_at"]),
    ("device_nonces", &["nonce", "at"]),
    (
        "layouts",
        &["member_id", "workspace_id", "device_id", "version", "layout", "updated_at", "updated_by", "unclaimed"],
    ),
    ("terminals", &["id", "workspace_id", "member_id", "token_id", "machine_id", "agent_id", "folder", "closed_at"]),
    // TraceService's run events (traces.rs), TimingService, TelemetryLayoutService and TelemetryEventService
    // (usage.rs), AuditEventService (auditlog.rs)
    ("agent_runs", &["id", "member_id", "channel_id", "status", "machine_id", "activity", "steps", "activity_at"]),
    (
        "run_events",
        &[
            "run_id",
            "seq",
            "at",
            "kind",
            "model",
            "tool",
            "call",
            "parent_call",
            "request",
            "text",
            "cut",
            "error",
            "tokens_in",
            "tokens_out",
            "tokens_cached",
            "cost_usd",
            "ms",
            "channel_id",
        ],
    ),
    ("run_event_batches", &["event_id", "run_id", "first_seq", "last_seq"]),
    ("run_logs", &["run_id", "blob", "bytes", "attached_at"]),
    ("events", &["id", "at", "workspace_id", "channel_id", "kind", "subject"]),
    ("blobs", &["sha256", "size", "held_on"]),
    ("workspace_blobs", &["workspace_id", "sha256"]),
    ("agent_settings", &["machine_id"]),
    ("members", &["created_at", "machine_id", "cwd"]),
    ("audit", &["id"]),
    (
        "app_timings",
        &["workspace_id", "member_id", "device", "app", "build", "name", "ms", "origin", "detail", "at", "received_at"],
    ),
    ("telemetry_layouts", &["id", "panels", "updated_at", "updated_by"]),
    // batch 3: reads (agents.rs, panes.rs)
    ("members", &["description", "wake", "session_id"]),
    ("agent_settings", &["folder", "model", "mcp", "resident", "limits", "mcp_servers", "permissions", "notes"]),
    ("agent_settings", &["voice", "voice_speed", "source", "updated_at", "updated_by"]),
    ("layouts", &["member_id", "workspace_id", "version", "layout", "updated_at", "updated_by", "device_id"]),
    ("layouts", &["unclaimed"]),
    ("devices", &["share_panes"]),
    // PaneService.ListPanes (panes.rs): pane_live is what Python's relay holds of each open pane (pane_live.py)
    ("panes", &["id", "workspace_id", "member_id", "machine_id", "extension", "pane", "format", "title"]),
    ("panes", &["opened_at", "closed_at", "close_reason"]),
    ("pane_live", &["pane_id", "away", "format", "title", "at"]),
    // ProjectService.ListProjects (projects.rs)
    ("items", &["kind", "body", "outcome", "held", "owner_id", "lead_id", "parent_id", "project_id", "channel_id"]),
    ("items", &["team", "goal", "priority", "start", "target", "deadline", "why", "appetite", "hill", "labels"]),
    ("items", &["done_when", "extra", "rank", "auto", "revision", "created_at", "updated_at", "closed_at"]),
    ("project_sources", &["item_id", "extension", "open", "target"]),
    ("item_people", &["item_id", "role", "member_id"]),
    ("item_links", &["id", "item_id", "kind", "target_id", "url"]),
    ("item_moves", &["id", "from_category", "to_category", "undone_at", "undo_of", "to_ref"]),
    ("item_moves", &["from_state", "to_state", "reason", "evidence", "from_ref"]),
    ("post_tasks", &["post_id", "item_id"]),
    ("text_refs", &["owner", "owner_id", "field", "start", "stop", "kind", "target", "written"]),
    ("kinds", &["workspace_id", "name", "spec"]),
    ("messages", &["item_id"]),
    ("channels", &["archived_at"]),
    // batch 3: work
    ("agent_runs", &["trigger_message_id", "started_at", "finished_at", "steps", "summary", "error", "cost_usd"]),
    ("channels", &["topic", "created_by", "created_at", "last_post_at", "post_count", "archived_at", "archived_by"]),
    ("channel_members", &["left_at"]),
    ("messages", &["in_thread", "also_in_channel", "item_id"]),
    ("mentions", &["message_id", "member_id"]),
    ("thread_follows", &["member_id", "post_id", "last_read_id"]),
    ("syncs", &["id", "channel_id", "in_thread", "path", "paused"]),
    ("items", &["parent_id", "project_id"]),
    ("post_tasks", &["item_id", "post_id"]),
    ("text_refs", &["owner", "owner_id", "field", "kind", "target"]),
    ("items", &["sprint_id", "milestone_id", "estimate", "labels", "body"]),
    ("item_refs", &["until"]),
    ("sprints", &["id", "workspace_id", "name"]),
    ("milestones", &["id", "workspace_id", "slug"]),
    // TodayService.GetToday (today.rs): pg.py adds node_streams.kinds before the Rust core starts (compose waits on it)
    ("node_streams", &["bound", "workspace_id", "kinds"]),
    // a board moving to another core (write, auth.rs caller)
    ("core_move", &["state", "moved_to"]),
    ("todos", &["id", "member_id", "text", "link", "position", "created_at", "done_at"]),
    ("post_pins", &["id", "member_id", "post_id", "workspace_id", "with_thread", "pinned_at"]),
    ("events", &["id", "workspace_id", "kind", "member_id", "channel_id"]),
    ("node_health", &["machine_id", "workspace_id"]),
    ("items", &["level", "ref", "title", "category", "owner_id", "closed_at"]),
    // batch 3: attention
    (
        "messages",
        &["kind", "edited_at", "item_id", "machine_id", "in_thread", "reply_to", "also_in_channel", "reply_count"],
    ),
    ("messages", &["last_reply_at", "last_reply_id"]),
    ("members", &["inbox_cursor"]),
    ("post_blocks", &["id", "message_id", "parent_id", "slot", "position", "body"]),
    ("reactions", &["message_id", "member_id", "emoji", "created_at"]),
    ("mentions", &["message_id", "member_id"]),
    ("thread_follows", &["member_id", "post_id", "last_read_id", "done_at", "followed_at"]),
    ("post_pins", &["member_id", "post_id", "with_thread"]),
    ("post_tasks", &["post_id", "item_id", "at"]),
    ("post_links", &["post_id", "url", "at"]),
    ("call_posts", &["post_id", "call_id"]),
    ("questions", &["id", "message_id", "machine_id", "pane", "kind", "text", "options", "state", "answer"]),
    ("questions", &["answered_by", "answered_at"]),
    ("permission_requests", &["id", "message_id", "asked_by", "machine_id", "rule", "list", "file", "why", "state"]),
    ("permission_requests", &["decided_by", "device", "result"]),
    ("requests", &["id", "workspace_id", "kind", "status", "created_by"]),
    ("needs_you_done", &["member_id", "message_id"]),
    ("agent_runs", &["trigger_message_id", "started_at"]),
    ("members", &["wake_machine_id", "spawned_machine_id"]),
    ("questions", &["member_id"]),
    ("permission_requests", &["created_at"]),
    // LaunchService (launch.rs)
    ("events_head", &["last"]),
    // batch C2a (channels.rs, status.rs, readstate.rs)
    ("channel_members", &["joined_at", "left_at", "last_read"]),
    ("channels", &["last_post_id", "item_id"]),
    ("channel_pins", &["id", "channel_id", "url", "title", "pinned_by", "created_at"]),
    ("channel_presence", &["channel_id", "member_id", "seen_at", "doing"]),
    ("message_attachments", &["message_id", "asset_id", "version_id", "position"]),
    ("agent_runs", &["id", "member_id", "channel_id", "status", "started_at", "activity", "activity_at"]),
    ("members", &["session_id", "session_status", "machine_id"]),
    ("items", &["channel_id", "owner_id"]),
    ("item_people", &["item_id", "member_id", "role"]),
    ("item_runs", &["item_id", "run_id"]),
    // workflow cards (linked.rs)
    ("workflows", &["id", "workspace_id", "name", "text", "enabled", "revision", "live_revision", "rejected_revision"]),
    ("workflow_runs", &["id", "workflow_id", "state", "started_at", "updated_at"]),
    // batch 4: Needs you records and follows (attention.rs)
    (
        "needs_records",
        &["workspace_id", "id", "source", "state", "kind", "app", "title", "msg", "progress", "members", "action"],
    ),
    ("needs_records", &["version", "updated_at"]),
    ("needs_seen", &["member_id", "workspace_id", "id", "version"]),
    ("needs_dismissed", &["member_id", "workspace_id", "id", "version"]),
    ("terminals", &["id", "workspace_id", "machine_id", "closed_at"]),
    ("node_streams", &["bound", "machine", "token_name"]),
    ("thread_follows", &["reason", "done_at", "followed_at", "last_read_id"]),
    // EventService.ListEvents (events.rs)
    ("events", &["at", "subject"]),
    ("devices", &["member_id", "token_id", "share_panes"]),
    // node.updated's node (event_nodes.rs)
    ("machine_keys", &["opens"]),
    ("machine_sessions", &["name", "member_id", "seen_at", "ram_mb", "procs", "top", "scratch_mb", "scratch_partial"]),
    ("resident_sessions", &["state_since"]),
    ("node_settings", &["workspace_id", "machine_id", "settings", "version", "awake"]),
    ("node_streams", &["version"]),
    ("items", &["counter"]),
    ("item_evidence", &["item_id"]),
    ("mirror_items", &["item_id", "tool", "remote_id"]),
    ("mirror_released", &["tool", "remote_id", "item_id", "at"]),
    ("mirror_pending", &["item_id"]),
    ("items", &["created_by", "todo_at", "outcome", "lead_id", "extra"]),
    ("item_links", &["created_at"]),
    ("text_refs_done", &["owner", "owner_id"]),
    // EventService.ListEvents (events.rs)
    ("events", &["at", "subject"]),
    ("devices", &["member_id", "token_id", "share_panes"]),
    // node.updated's node (event_nodes.rs)
    ("machine_keys", &["opens"]),
    ("machine_sessions", &["name", "member_id", "seen_at", "ram_mb", "procs", "top", "scratch_mb", "scratch_partial"]),
    ("resident_sessions", &["state_since"]),
    ("node_settings", &["workspace_id", "machine_id", "settings", "version", "awake"]),
    ("node_streams", &["version"]),
];

/// Python's writer lock (pg.py WRITER_LOCK, "mb"): every write transaction takes it first (db.transaction).
const WRITER_LOCK: i64 = 0x6D62;

pub use timing::Timed;
/// A call's connection and its write transaction, their statements timed for Server-Timing (timing.rs).
pub type Db = Timed<deadpool_postgres::Object>;
pub type Tx<'a> = Timed<deadpool_postgres::Transaction<'a>>;

pub struct Core {
    pub pool: deadpool_postgres::Pool,
    buckets: Buckets,
    /// What signs media links, as Python's core signs them (app.py `load_secret`): MB_SECRET, else $MB_DATA/secret.
    secret: Vec<u8>,
    /// What X-MB-As is signed with (auth.rs `claimed`): app.py `derive("x-mb-as/v1")`, never the secret itself.
    signs_as: Vec<u8>,
    /// What X-MB-Stream-Serves is signed with (stream.rs): `derive("x-mb-stream-serves/v1")`.
    signs_stream: Vec<u8>,
    /// Python's core, for what only it answers (`to_python`): MB_PYTHON_URL, else http://127.0.0.1:8787.
    python: String,
    /// The calls Caddy sends this core (MB_RUST_CALLS, the hosted edge's rust-calls): a stream's are run here too.
    rust_calls: stream::Lines<Vec<regex::Regex>>,
    /// The kinds of frame this core serves itself on a stream (MB_RUST_STREAM, the hosted edge's rust-stream).
    rust_stream: stream::Lines<Vec<(String, String)>>,
    /// Its own routes, for the calls that come over a stream.
    router: OnceLock<Router>,
    /// Held (read) by each stream call while it runs: stopping waits for them (stream.rs `drained`).
    stream_calls: tokio::sync::RwLock<()>,
    themes: Arc<themes::Files>,
    /// The bucket MB_STORAGE=s3 names, when its keys are set too: big files' stream links are signed here.
    pub bucket: Option<bucket::Bucket>,
    /// What Postgres NOTIFYs, for whatever waits on it (feed.rs): ListEvents' long polls.
    pub feed: Arc<feed::Feed>,
}

/// One call's database connection and caller, with what every implementation does to its request and answer.
/// [Needs you, Asked of you], each item (post, its channel, kind) (attention.rs `waiting_in`).
pub type WaitingLists = Vec<Vec<(i64, i64, &'static str)>>;
/// The workspace and its WaitingLists, kept for one request.
pub type Waiting = Arc<OnceLock<(i64, WaitingLists)>>;

pub struct Call {
    pub db: Db,
    pub p: Principal,
    pub core: Arc<Core>,
    /// The workspace the call checked (workspace.rs), for its answer's names.
    pub w: Arc<OnceLock<Workspace>>,
    /// Needs you and Asked of you as the caller's first read of them made them (attention.rs `waiting_in`), with
    /// their workspace: GetLaunch's parts that list them (Needs you, Asked, Today) read them once.
    pub waiting: Waiting,
    pub themes: Arc<themes::Files>,
    /// Set once the call opens a write (`write`): after that, nothing it returns may go to Python (`handed`).
    pub wrote: Arc<AtomicBool>,
    /// The request's headers, as Python's `request.headers` (a link naming this core: CreatePairing).
    pub headers: HeaderMap,
    /// The client's address, as a request handed to Python's core carries it (GetLaunch's parts).
    pub address: String,
}

impl Call {
    /// The request as its message: refused (400) as Python's parse refuses it.
    pub fn parse<T: serde::de::DeserializeOwned>(&self, given: Value) -> Result<T, ApiError> {
        serde_json::from_value(given).map_err(|e| ApiError::bad(e.to_string()))
    }

    /// A broken protovalidate rule, as typed/routes.py answers it (422, each violation's field and words).
    pub fn violation(&self, field: &str, message: &str) -> ApiError {
        self.violations(&[(field, message.to_string())])
    }

    /// Every broken rule, in the request's field order, as typed/routes.py answers them.
    pub fn violations(&self, broken: &[(&str, String)]) -> ApiError {
        let said: Vec<String> = broken.iter().map(|(f, m)| format!("{f}: {m}")).collect();
        let mut e = ApiError::new(422, "invalid_request", said.join("; "));
        e.more.insert("violations".into(), broken.iter().map(|(f, m)| json!({"field": f, "message": m})).collect());
        e
    }

    /// A write: one transaction that holds Python's writer lock first (db.transaction), rolled back unless committed.
    pub async fn write(&mut self) -> Result<Tx<'_>, ApiError> {
        self.wrote.store(true, Ordering::SeqCst);
        let spent = self.db.spent.clone();
        let tx = Timed { c: spent.time(self.db.c.transaction()).await?, spent };
        tx.execute("SELECT pg_advisory_xact_lock($1)", &[&WRITER_LOCK]).await?;
        // in a statement of its own, after the lock: a write that waited while a freeze committed sees it (pg.py begin)
        if let Some(row) = tx.query_opt("SELECT moved_to FROM core_move", &[]).await? {
            return Err(ApiError::moving(row.get(0)));
        }
        Ok(tx)
    }

    /// A read mark (board.read_channel, replies.read, the inbox cursor): one UPDATE on the call's own connection, as
    /// Python's run outside a transaction, so no writer lock, and let through while the board moves (pg.py WHILE_MOVING).
    pub async fn mark(&self, sql: &str, params: &[&(dyn tokio_postgres::types::ToSql + Sync)]) -> Result<(), ApiError> {
        self.wrote.store(true, Ordering::SeqCst);
        self.db.execute(sql, params).await?;
        Ok(())
    }

    /// The answer as the response message `T` writes it: protobuf's standard JSON, whole numbers as integers (Python's
    /// jsonout.as_json). Built as JSON by the call, read back through `T`, so a field the message hasn't fails here.
    pub fn answer<T: serde::Serialize + serde::de::DeserializeOwned>(&self, built: Value) -> Result<Value, ApiError> {
        Ok(ints(self.typed::<T>(built)?))
    }

    /// `built` as the message `T` writes it, its numbers as protobuf's JSON has them (a conflict's `current`, which
    /// Python writes with MessageToDict).
    pub fn typed<T: serde::Serialize + serde::de::DeserializeOwned>(&self, built: Value) -> Result<Value, ApiError> {
        let typed: T = serde_json::from_value(built).map_err(|e| {
            eprintln!("answer: {e}");
            ApiError::new(500, "internal", "core built an answer its own types refuse")
        })?;
        Ok(serde_json::to_value(typed).unwrap_or(Value::Null))
    }
}

/// An audit row, as audit.record writes one for a member with no token: in their first workspace (1 for none).
pub async fn audit(tx: &Tx<'_>, member_id: i64, action: &str, target: &str, detail: Value) -> Result<(), ApiError> {
    let ws = "SELECT workspace_id FROM workspace_members WHERE member_id = $1 ORDER BY workspace_id LIMIT 1";
    let ws: i64 = tx.query_opt(ws, &[&member_id]).await?.map_or(1, |r| r.get(0));
    let detail = detail.as_object().is_some_and(|o| !o.is_empty()).then(|| py::dumps(&detail, true));
    tx.execute(
        "INSERT INTO audit (at, workspace_id, member_id, token_id, token_kind, action, target, detail) \
         VALUES ($1, $2, $3, NULL, NULL, $4, $5, $6)",
        &[&now(), &ws, &member_id, &action, &target, &detail],
    )
    .await?;
    Ok(())
}

/// Members by handle, as ids and the summaries a pill draws (typed/v1bits.py members).
pub async fn members<'a>(
    call: &Call,
    handles: impl Iterator<Item = &'a str>,
) -> Result<(HashMap<String, String>, Vec<Value>), ApiError> {
    let mut wanted: Vec<String> = handles.map(|h| h.trim_start_matches('@').to_string()).collect();
    wanted.sort();
    wanted.dedup();
    if wanted.is_empty() {
        return Ok((HashMap::new(), vec![]));
    }
    let rows = call
        .db
        .query(
            "SELECT m.id, m.handle, m.name, m.kind, CASE WHEN m.kind = 'agent' THEN COALESCE(cs.harness, cps.harness, \
             CASE WHEN cs.member_id IS NOT NULL OR cps.member_id IS NOT NULL THEN 'claude' END) END AS harness \
             FROM members m LEFT JOIN agent_settings cs ON cs.member_id = m.id \
             LEFT JOIN agent_settings cps ON cps.member_id = m.parent_id WHERE m.handle = ANY($1)",
            &[&wanted],
        )
        .await?;
    let (mut ids, mut out) = (HashMap::new(), vec![]);
    for r in rows {
        let (id, handle, name, kind, harness): (i64, String, String, String, Option<String>) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        ids.insert(handle.clone(), format!("mem_{id}"));
        let kind = match kind.as_str() {
            "human" => Some("KIND_PERSON"),
            "agent" => Some("KIND_AGENT"),
            "robot" => Some("KIND_ROBOT"),
            _ => None,
        };
        let shown = if name.is_empty() { handle.clone() } else { name };
        let mut m = json!({"id": format!("mem_{id}"), "handle": handle, "name": shown, "kind": kind});
        if let Some(h) = harness.filter(|_| kind == Some("KIND_AGENT")) {
            m["harness"] = json!({"id": h});
        }
        out.push(m);
    }
    Ok((ids, out))
}

/// app.py `derive`: a key of core's own for `label`, from its signing secret.
fn derive(secret: &[u8], label: &str) -> Vec<u8> {
    use hmac::Mac;
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret).expect("HMAC takes any key");
    mac.update(format!("derive:{label}").as_bytes());
    mac.finalize().into_bytes().to_vec()
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Seconds since the epoch as a Timestamp's JSON, cut to milliseconds as Python's /v1 cuts them (common.py iso):
/// `2026-12-01T01:58:27.424Z`, or no fraction when it's a whole second.
pub fn stamp(t: f64) -> String {
    // as Python's datetime.fromtimestamp: whole seconds and the fraction apart, the fraction's microseconds rounded
    // half to even, then cut to milliseconds (`(t * 1e6).round()` rounded the product, 1 ms off now and then)
    let (mut secs, mut us) = (t.trunc() as i64, (t.fract() * 1e6).round_ties_even() as i64);
    if us >= 1_000_000 {
        (secs, us) = (secs + 1, us - 1_000_000);
    } else if us < 0 {
        (secs, us) = (secs - 1, us + 1_000_000);
    }
    stamp_ms(secs * 1000 + us.div_euclid(1000))
}

/// A time core keeps as seconds, as Python's convert.py `stamp` writes it in a Linked card: the float's nanoseconds
/// (`FromNanoseconds(int(t * 1e9))`), which a client reads to the millisecond, so cut down, not rounded: 1 ms under
/// `stamp`'s now and then (`…53.1149998` is .114 here, .115 there).
pub fn stamp_ns(t: f64) -> String {
    stamp_ms(((t * 1e9) as i64).div_euclid(1_000_000))
}

/// Milliseconds since the epoch as a Timestamp's JSON.
fn stamp_ms(ms: i64) -> String {
    let (secs, ms) = (ms.div_euclid(1000), ms.rem_euclid(1000));
    let (days, day) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // the civil date of a day count (Howard Hinnant's days_from_civil, backwards)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let frac = if ms == 0 { String::new() } else { format!(".{ms:03}") };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{frac}Z", day / 3600, day % 3600 / 60, day % 60)
}

/// Plain JSON with its whole numbers as integers (jsonout.ints): a Value's 5.0 is 5, as Python writes it.
pub fn ints(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_992.0 {
                json!(f as i64)
            } else {
                Value::Number(n)
            }
        }
        Value::Array(a) => Value::Array(a.into_iter().map(ints).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, ints(v))).collect()),
        v => v,
    }
}

/// A path or query value, given as text, as its field's JSON (typed/routes.py from_text): true or false, numbers and
/// enums as themselves, a date (YYYY-MM-DD) as its parts, a Ref as {"id"} when shaped as an id (job_12), else {"name"},
/// a oneof (ObjectRef) as the member the text fits; anything else as text, for the parse to refuse.
fn from_text(f: &FieldDescriptor, text: &str) -> Value {
    let pool = pointman_types::pool();
    let kind = match f.kind() {
        FieldKind::Singular(k) | FieldKind::List(k) => k,
        FieldKind::Map { .. } => return text.into(),
    };
    match kind {
        SingularKind::Scalar(ScalarType::Bool) => match text.to_lowercase().as_str() {
            "true" | "1" => true.into(),
            "false" | "0" => false.into(),
            _ => text.into(),
        },
        SingularKind::Scalar(ScalarType::Int32 | ScalarType::Uint32 | ScalarType::Sint32) => {
            text.parse::<i64>().map_or(text.into(), Value::from)
        }
        SingularKind::Scalar(ScalarType::Double | ScalarType::Float) => {
            text.parse::<f64>().map_or(text.into(), Value::from)
        }
        SingularKind::Enum(e) => {
            let e = pool.enumeration(e);
            let short = e.full_name().rsplit('.').next().unwrap_or("");
            let prefix = format!("{}_", pointman_client::doors::snake(short).to_uppercase());
            let names: Vec<&str> = e.values().iter().map(|v| v.name()).collect();
            let upper = format!("{prefix}{}", text.to_uppercase());
            if names.contains(&upper.as_str()) && !names.contains(&text) {
                upper.into()
            } else if let Ok(n) = text.parse::<i32>() {
                n.into() // json_format reads digits as the enum's number, which protovalidate's defined_only checks
            } else {
                text.into()
            }
        }
        SingularKind::Message(m) => {
            let msg = pool.message(m);
            if msg.full_name() == "google.type.Date" {
                return day(text)
                    .map_or(text.into(), |(year, month, day)| json!({"year": year, "month": month, "day": day}));
            }
            let short = msg.full_name().rsplit('.').next().unwrap_or("");
            let names: Vec<&str> = msg.fields().iter().map(|f| f.name()).collect();
            let named = names.contains(&"name");
            if short.ends_with("Ref") && short != "ObjectRef" && (named || names == ["id"]) {
                let shaped = text.split_once('_').is_some_and(|(a, b)| {
                    !a.is_empty()
                        && a.bytes().all(|c| c.is_ascii_lowercase())
                        && !b.is_empty()
                        && b.bytes().all(|c| c.is_ascii_digit())
                });
                return if !named || shaped {
                    json!({"id": text})
                } else {
                    json!({"name": text.trim_start_matches(['@', '#'])})
                };
            }
            // its own oneofs' members, not the one proto3 makes for each `optional` field
            let members: Vec<&FieldDescriptor> = msg
                .oneofs()
                .iter()
                .filter(|o| !o.is_synthetic())
                .flat_map(|o| o.field_indices().iter().map(|&i| &msg.fields()[usize::from(i)]))
                .collect();
            let scalar = |f: &FieldDescriptor| !matches!(f.kind(), FieldKind::Singular(SingularKind::Message(_)));
            // an id first: its prefix says which (mem_7 would match a handle's pattern too)
            for f in &members {
                if let FieldKind::Singular(SingularKind::Message(inner)) = f.kind() {
                    let prefix = pool.message(inner).options().and_then(|o| text_option(o, &["pointman.v1.id_prefix"]));
                    if prefix.is_some_and(|p| !p.is_empty() && text.starts_with(&format!("{p}_"))) {
                        return json!({f.json_name(): {"id": text}});
                    }
                }
            }
            for f in members.iter().filter(|f| scalar(f)) {
                let pattern = f.options().and_then(|o| text_option(o, &["buf.validate.field", "string", "pattern"]));
                // Python's re.match: from the start, not the whole text
                if pattern.is_none_or(|p| regex::Regex::new(&format!("^(?:{p})")).is_ok_and(|re| re.is_match(text))) {
                    return json!({f.json_name(): text});
                }
            }
            match (members.iter().find(|f| scalar(f)), members.first()) {
                (Some(f), _) => json!({f.json_name(): text}),
                (None, Some(f)) => json!({f.json_name(): {"id": text}}),
                (None, None) => text.into(),
            }
        }
        _ => text.into(),
    }
}

/// YYYY-MM-DD as a real day's year, month and day (Python's date.fromisoformat after its pattern).
pub(crate) fn day(text: &str) -> Option<(i64, i64, i64)> {
    let b = text.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| {
        text[r.clone()].bytes().all(|c| c.is_ascii_digit()).then(|| text[r].parse::<i64>().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (y >= 1 && (1..=12).contains(&m) && d >= 1 && d <= days[(m - 1) as usize]).then_some((y, m, d))
}

/// A custom option's text, by reflection: an extension of `options`, then fields within it (buf.validate.field's
/// string.pattern).
fn text_option<O: buffa::Message + buffa::MessageName>(options: &O, path: &[&str]) -> Option<String> {
    let mut v = pointman_client::doors::option(pointman_types::pool(), options, path[0])?;
    for name in &path[1..] {
        let buffa_descriptor::reflect::Value::Message(m) = v else { return None };
        v = pointman_client::doors::get(&m, name)?.clone();
    }
    match v {
        buffa_descriptor::reflect::Value::String(s) => Some(s),
        _ => None,
    }
}

/// A GET's or DELETE's query as its request's JSON (routes.py from_query): each value as its field's type, a repeated
/// field's every value, a list's page as `after` and `limit`.
fn from_query(input: &str, query: Vec<(String, String)>) -> Map<String, Value> {
    let fields = pointman_types::pool().message_by_name(input).map(|m| m.fields()).unwrap_or(&[]);
    let paged = fields.iter().any(|f| f.name() == "page");
    let mut given = Map::new();
    for (name, value) in query {
        if paged && (name == "after" || name == "limit") {
            let page = given.entry("page").or_insert_with(|| json!({}));
            page[name.as_str()] = match name.as_str() {
                "limit" => value.parse::<i64>().map_or(value.clone().into(), Value::from),
                _ => value.into(),
            };
            continue;
        }
        match fields.iter().find(|f| f.name() == name || f.json_name() == name) {
            Some(f) if matches!(f.kind(), FieldKind::List(_)) => {
                if let Value::Array(a) = given.entry(f.json_name()).or_insert_with(|| json!([])) {
                    a.push(from_text(f, &value));
                }
            }
            Some(f) => {
                given.insert(f.json_name().into(), from_text(f, &value));
            }
            None => {
                given.insert(name, value.into()); // for the parse to refuse, as Python's does
            }
        }
    }
    given
}

/// The first field `given` (a message of type `m`, as JSON) sets that the message hasn't, at any depth: Python's parse
/// refuses it (400), where buffa's would drop it. A retired (reserved) name is dropped, not refused, as Python drops
/// it (routes.py without_reserved_fields). Well-known types (Struct, Timestamp) hold what they like.
fn unknown(given: &mut Value, m: buffa_descriptor::MessageIndex) -> Option<String> {
    let pool = pointman_types::pool();
    let d = pool.message(m);
    let Value::Object(o) = given else { return None };
    if d.full_name().starts_with("google.") {
        return None;
    }
    let reserved: Vec<String> = pool
        .file_containing_symbol(d.full_name())
        .and_then(|f| find_proto(&f.message_type, d.full_name(), f.package.as_deref().unwrap_or("")))
        .map(|p| p.reserved_name.clone())
        .unwrap_or_default();
    o.retain(|k, _| !reserved.contains(k));
    let name = d.full_name().rsplit('.').next().unwrap_or("");
    for (k, v) in o.iter_mut() {
        let Some(f) = d.fields().iter().find(|f| f.json_name() == k || f.name() == k) else {
            return Some(format!("{name} has no field named \"{k}\""));
        };
        let inner = match f.kind() {
            FieldKind::Singular(SingularKind::Message(sub)) => unknown(v, sub),
            FieldKind::List(SingularKind::Message(sub)) => v.as_array_mut()?.iter_mut().find_map(|x| unknown(x, sub)),
            FieldKind::Map { value: SingularKind::Message(sub), .. } => {
                v.as_object_mut()?.values_mut().find_map(|x| unknown(x, sub))
            }
            _ => None,
        };
        if let Some(why) = inner {
            return Some(format!("{name}.{k}: {why}"));
        }
    }
    None
}

/// A message's DescriptorProto inside a file's, by its full name (for what the linked descriptor drops: reserved names).
fn find_proto<'a>(
    in_: &'a [buffa_descriptor::generated::descriptor::DescriptorProto],
    full: &str,
    scope: &str,
) -> Option<&'a buffa_descriptor::generated::descriptor::DescriptorProto> {
    in_.iter().find_map(|d| {
        let here = format!("{scope}.{}", d.name.as_deref().unwrap_or(""));
        if here == full {
            Some(d)
        } else {
            find_proto(&d.nested_type, full, &here)
        }
    })
}

struct Route {
    method: String,
    http: Method,
    input: String,
    output: String,
    callers: Vec<String>,
    handler: Handler,
}

/// Whether a call that came back `to_python` may go on to Python over HTTP: not once it has written (500: it may have
/// done it, so it's never done twice), nor when the board signed it (409: the board runs it itself, as its agent).
fn handed(wrote: bool, signed: bool, why: &str) -> Result<(), ApiError> {
    if wrote {
        return Err(ApiError::new(500, "internal", format!("core wrote, then couldn't answer: {why}")));
    }
    if signed {
        return Err(ApiError::new(409, "to_python", format!("Python's core answers this: {why}; nothing was done")));
    }
    Ok(())
}

/// The log line for a call the board signed (X-MB-As, MB-1029): what was asked, the answer's status, how long it took
/// and the agent it was for, once checked ("?" when it was refused before then). Never the header or the token.
fn signed_line(method: &Method, path: &str, status: u16, took: std::time::Duration, member: Option<&i64>) -> String {
    let member = member.map_or("?".to_string(), |m| m.to_string());
    format!("signed call: {method} {path} {status} {} ms member {member}", took.as_millis())
}

/// One call: its caller checked (`member`: the agent a signed call is for, once checked), its request built from the
/// body or query and the path, then its implementation.
#[allow(clippy::too_many_arguments)]
async fn endpoint(
    core: Arc<Core>,
    route: Arc<Route>,
    headers: HeaderMap,
    path: HashMap<String, String>,
    peer: SocketAddr,
    uri: axum::http::Uri,
    body: Bytes,
    member: &OnceLock<i64>,
    spent: &Arc<timing::Spent>,
) -> Result<Response, ApiError> {
    let begun = tokio::time::Instant::now(); // what's handed to Python must be answered by a deadline from here
    let query = match Query::<Vec<(String, String)>>::try_from_uri(&uri) {
        Ok(Query(q)) => q,
        Err(_) => return Err(ApiError::bad("the query isn't readable")), // never as no query: a list unfiltered
    };
    // a call Python placed on an agent (X-MB-As) never goes back to Python over HTTP, where it would be the token's
    // member's: Python runs it itself on this answer, which says nothing was done
    let signed = headers.contains_key("x-mb-as");
    let pass = |why: &str| handed(false, true, why).unwrap_err();
    // the client's address as Caddy gives it, as uvicorn's proxy_headers gives Python's core
    let address = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map_or(peer.ip().to_string(), |a| a.trim().to_string());
    // a node reading its owner's Needs you, records or events (`Pointman-Reads-As: owner`) is Python's: its read is
    // kept in the audit
    if headers.contains_key("pointman-reads-as")
        && matches!(
            route.input.as_str(),
            "pointman.v1.ListNeedsYouRequest" | "pointman.v1.ListNeedRecordsRequest" | "pointman.v1.ListEventsRequest"
        )
        && !signed
    {
        return Ok(python::pass(&core.python, &route.http, &uri, &headers, &address, body, begun).await);
    }
    // every number in a JSON body within ±2^53, before the sign-in, as /v1's `bounded` checks it (numbers.py)
    let json = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim().to_lowercase());
    if json.is_some_and(|k| k == "application/json" || (k.starts_with("application/") && k.ends_with("+json"))) {
        // a body serde can't read (NaN, Infinity, 1e400 are refused in Python's words) or a whole number past i64
        // (read here as a float; 19 digits: one below -2^63 fits u64), Python answers
        match serde_json::from_slice::<Value>(&body) {
            Err(_) if !body.is_empty() => {
                if signed {
                    return Err(pass("a body this core can't read"));
                }
                return Ok(python::pass(&core.python, &route.http, &uri, &headers, &address, body, begun).await);
            }
            Ok(v) => {
                if let Some(why) = unbounded(&v) {
                    if body.split(|c| !c.is_ascii_digit()).any(|run| run.len() >= 19) {
                        if signed {
                            return Err(pass("a number past 64 bits"));
                        }
                        return Ok(python::pass(&core.python, &route.http, &uri, &headers, &address, body, begun).await);
                    }
                    return Err(ApiError::bad(why));
                }
            }
            _ => {}
        }
    }
    // a connection only once the body is this core's: a hand-off above holds none while Python answers
    let db = timing::Timed { c: core.pool.get().await?, spent: spent.clone() };
    let target = uri.path_and_query().map_or(uri.path(), |p| p.as_str());
    let signed_by = auth::Signed { key: &core.signs_as, target, body: &body };
    let (p, said) = auth::caller(&db, &core.buckets, &route.http, &headers, &address, &signed_by).await?;
    let _ = member.set(p.member_id);
    let allowed = |c: &str| match c {
        "people" => p.caller() == 1,
        "agents" => p.caller() == 2,
        "nodes" => p.caller() == 3,
        _ => false,
    };
    if !route.callers.iter().any(|c| allowed(c)) {
        return Err(ApiError::forbidden(format!("{} is for {}", route.method, route.callers.join(" and "))));
    }
    let mut given = if route.http == Method::POST || route.http == Method::PATCH {
        match serde_json::from_slice::<Value>(&body) {
            _ if body.is_empty() => Map::new(),
            Ok(Value::Object(o)) => o,
            Ok(_) => {
                let name = route.input.rsplit('.').next().unwrap_or("");
                return Err(ApiError::bad(format!("the body is a {name} object")));
            }
            Err(_) => return Err(ApiError::bad("the body isn't JSON")),
        }
    } else {
        from_query(&route.input, query)
    };
    let fields = pointman_types::pool().message_by_name(&route.input).map(|m| m.fields()).unwrap_or(&[]);
    for (var, value) in path {
        let (outer, inner) = var.split_once("__").unwrap_or((var.as_str(), ""));
        let Some(f) = fields.iter().find(|f| f.name() == outer) else {
            return Err(ApiError::new(500, "internal", format!("the path names {var}, which the request hasn't")));
        };
        if inner.is_empty() {
            given.insert(f.json_name().into(), from_text(f, &value));
            continue;
        }
        // the resource's own id, in the path: the path's, whatever the body says
        let Value::Object(held) = given.entry(f.json_name()).or_insert_with(|| json!({})) else {
            return Err(ApiError::bad(format!("{}: an object", f.json_name())));
        };
        match from_text(f, &value) {
            // a Ref's id or name (routes.py: a name there finds it too); any other message's id is the text
            Value::Object(text) if inner == "id" && text.keys().all(|k| k == "id" || k == "name") => held.extend(text),
            _ => {
                held.insert(inner.to_string(), value.into());
            }
        }
    }
    let mut given = Value::Object(given);
    if let Some(why) = pointman_types::pool().message_index(&route.input).and_then(|m| unknown(&mut given, m)) {
        return Err(ApiError::bad(why));
    }
    let who = p.clone();
    let w = Arc::new(OnceLock::new());
    let wrote = Arc::new(AtomicBool::new(false));
    let call = Call {
        db,
        p,
        core: core.clone(),
        w: w.clone(),
        waiting: Default::default(),
        themes: core.themes.clone(),
        wrote: wrote.clone(),
        headers: headers.clone(),
        address: address.clone(),
    };
    let mut out = match (route.handler)(call, given).await {
        Err(e) if e.code == "to_python" => {
            eprintln!("to python: {} {}: {}", route.method, uri.path(), e.message);
            handed(wrote.load(Ordering::SeqCst), signed, &e.message)?;
            return Ok(python::pass(&core.python, &route.http, &uri, &headers, &address, body, begun).await);
        }
        out => out?,
    };
    // a connection for the names, once the call's own is back in the pool: never two held at once, so a full pool
    // can't leave every request waiting on a second one
    let fills = timing::Timed { c: core.pool.get().await?, spent: spent.clone() };
    let in_workspace = fields.iter().any(|f| f.name() == "workspace");
    refs::fill(&fills, &who, &mut out, &route.output, in_workspace, w.get()).await?;
    let status = if route.method.starts_with("Create") { StatusCode::CREATED } else { StatusCode::OK };
    let mut r = (status, axum::Json(out)).into_response();
    for (k, v) in said {
        if let Ok(v) = HeaderValue::from_str(&v) {
            r.headers_mut().insert(k, v);
        }
    }
    Ok(r)
}

/// numbers.py `problem`: the first number in a value past ±2^53 (depth first, in the order it came), where it is and
/// why, in Python's words.
fn unbounded(v: &Value) -> Option<String> {
    const MAX: f64 = 9_007_199_254_740_992.0;
    let mut todo = vec![(v, String::new())];
    while let Some((v, at)) = todo.pop() {
        match v {
            Value::Object(o) => todo.extend(o.iter().rev().map(|(k, x)| (x, format!("{at}.{k}")))),
            Value::Array(a) => todo.extend(a.iter().enumerate().rev().map(|(i, x)| (x, format!("{at}[{i}]")))),
            Value::Number(n)
                if match (n.as_i64(), n.as_u64()) {
                    (Some(i), _) => i.unsigned_abs() > 1 << 53,
                    (_, Some(u)) => u > 1 << 53,
                    _ => n.as_f64().is_some_and(|f| f.abs() > MAX),
                } =>
            {
                // a float as Python's {x:g} writes it (always with an exponent past 2^53), a whole number in full
                let shown = if n.is_f64() {
                    let e = format!("{:.5e}", n.as_f64().unwrap_or_default());
                    let (m, exp) = e.split_once('e').unwrap_or((&e, "0"));
                    let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
                    let exp: i32 = exp.parse().unwrap_or(0);
                    format!("{m}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
                } else {
                    n.to_string()
                };
                let at = at.trim_start_matches('.');
                let why = format!("{shown} is past ±2^53, the most a number may be");
                return Some(if at.is_empty() { why } else { format!("{at}: {why}") });
            }
            _ => {}
        }
    }
    None
}

/// Every route of `CALLS` at its door's path (and its twin), as Python's typed/routes.py serves them.
pub fn router(core: Arc<Core>) -> Router {
    let doors = pointman_client::doors::doors(pointman_types::pool());
    let mut r = Router::new()
        .route("/v1/_core/calls", get(|| async { axum::Json(json!({"core": "rust", "calls": calls()})) }))
        .route("/v1/health", get(|| async { axum::Json(json!({"ok": true, "core": "rust"})) }))
        .route("/v1/stream", {
            let core = core.clone();
            get(
                move |ws: axum::extract::ws::WebSocketUpgrade,
                      ConnectInfo(peer): ConnectInfo<SocketAddr>,
                      h: HeaderMap| { stream::open(core.clone(), ws, peer, h) },
            )
        });
    // each path and method's calls: more than one when they differ only by a custom verb (`:cancel`, `:retry`)
    type Group = Vec<(Option<(String, String)>, Arc<Route>)>;
    let mut routes: BTreeMap<(String, Method), Group> = BTreeMap::new();
    for (service, method, handler) in CALLS {
        let door = doors
            .iter()
            .filter(|s| s.service == *service)
            .flat_map(|s| &s.methods)
            .find(|m| m.method == *method)
            .unwrap_or_else(|| panic!("{service}.{method} has no door in the protos"));
        let http: Method = door.http.parse().expect("a door's method is HTTP's");
        let route = Arc::new(Route {
            method: method.to_string(),
            http: http.clone(),
            input: door.input.clone(),
            output: door.output.clone(),
            callers: door.callers.clone(),
            handler: *handler,
        });
        for path in door.path.iter().chain(door.twin.iter()) {
            let path = path.replace('.', "__");
            // a custom verb after a path's variable (`/jobs/{job__id}:cancel`): axum takes one variable a segment and
            // nothing beside it, so the route is the variable's alone, and its value's `:cancel` picks the call
            let (path, verb) = match path.rsplit_once("}:") {
                Some((head, verb)) if !verb.contains('/') => {
                    let var = head.rsplit_once('{').map_or("", |(_, v)| v).to_string();
                    (format!("{head}}}"), Some((var, format!(":{verb}"))))
                }
                _ => (path, None),
            };
            routes.entry((path, http.clone())).or_default().push((verb, route.clone()));
        }
    }
    for ((path, http), mut group) in routes {
        group.sort_by_key(|(verb, _)| verb.is_none()); // a verb's call before the bare path's
        let (core, group) = (core.clone(), Arc::new(group));
        let handle = move |ConnectInfo(peer): ConnectInfo<SocketAddr>,
                           headers: HeaderMap,
                           vars: Option<Path<HashMap<String, String>>>,
                           uri: axum::http::Uri,
                           body: Bytes| {
            let (core, group) = (core.clone(), group.clone());
            let mut vars = vars.map(|Path(v)| v).unwrap_or_default();
            async move {
                let picked = group.iter().find(|(verb, _)| match verb {
                    Some((var, verb)) => vars.get(var).is_some_and(|v| v.ends_with(verb.as_str())),
                    None => true,
                });
                let Some((verb, route)) = picked else {
                    return ApiError::new(404, "not_found", "Not Found").into_response();
                };
                if let Some((var, verb)) = verb {
                    if let Some(v) = vars.get_mut(var) {
                        v.truncate(v.len() - verb.len());
                    }
                }
                let started = std::time::Instant::now();
                let signed = headers.contains_key("x-mb-as");
                let (path, from) = (uri.path().to_string(), peer.ip());
                let (member, spent) = (OnceLock::new(), Arc::default());
                let mut r = endpoint(core, route.clone(), headers, vars, peer, uri, body, &member, &spent)
                    .await
                    .into_response();
                // core's own time, as Python's ServerTiming says it (an answer Python gave, passed on, keeps Python's)
                if let Ok(v) = HeaderValue::from_str(&spent.header(started.elapsed())) {
                    r.headers_mut().entry("server-timing").or_insert(v);
                }
                // one line a call: a signed one as an agent's, any other with where it came from (Caddy, or the
                // board relaying a stream call) and which core answered, so every path's calls are counted here
                let (status, took) = (r.status().as_u16(), started.elapsed());
                if signed {
                    eprintln!("{}", signed_line(&route.http, &path, status, took, member.get()));
                } else {
                    let core = r.headers().get("x-pointman-core").and_then(|v| v.to_str().ok()).unwrap_or("rust");
                    eprintln!("call: {} {path} {status} {} ms from {from} {core}", route.http, took.as_millis());
                }
                r
            }
        };
        let filter = MethodFilter::try_from(http).expect("GET, POST, PATCH or DELETE");
        r = r.route(&path, on(filter, handle));
    }
    // (an answer Python's core gave, passed on, keeps its own: `python`)
    let r = r.layer(axum::middleware::map_response(|mut r: Response| async move {
        r.headers_mut().entry("x-pointman-core").or_insert(HeaderValue::from_static("rust"));
        r
    }));
    let _ = core.router.set(r.clone());
    r
}

/// What this core answers, by full method name.
pub fn calls() -> Vec<String> {
    CALLS.iter().map(|(s, m, _)| format!("pointman.v1.{s}.{m}")).collect()
}

impl Core {
    /// A pool on `database_url`, refused when the database lacks a table or column the calls use, or `themes` (the
    /// built-in themes and their schema.toml) isn't there.
    pub async fn connect(database_url: &str, size: usize, themes: &std::path::Path) -> anyhow::Result<Arc<Core>> {
        let themes = Arc::new(themes::Files::read(themes)?);
        let pg: tokio_postgres::Config = database_url.parse()?;
        let manager = deadpool_postgres::Manager::new(pg, tokio_postgres::NoTls);
        // waiting for a connection ends in 5 s with a 503, never a hang Caddy can't see
        let pool = deadpool_postgres::Pool::builder(manager)
            .max_size(size)
            .runtime(deadpool_postgres::Runtime::Tokio1)
            .wait_timeout(Some(std::time::Duration::from_secs(5)))
            .create_timeout(Some(std::time::Duration::from_secs(5)))
            .build()?;
        let db = pool.get().await?;
        for (table, columns) in SCHEMA {
            let have: Vec<String> = db
                .query(
                    "SELECT column_name::text FROM information_schema.columns WHERE table_schema = current_schema() \
                     AND table_name = $1",
                    &[table],
                )
                .await?
                .iter()
                .map(|r| r.get(0))
                .collect();
            let missing: Vec<&&str> = columns.iter().filter(|c| !have.iter().any(|h| h == *c)).collect();
            anyhow::ensure!(missing.is_empty(), "the database's {table} lacks {missing:?}: start Python's core first");
        }
        drop(db);
        let secret = match std::env::var("MB_SECRET").ok().filter(|s| !s.is_empty()) {
            Some(s) => s,
            None => std::env::var("MB_DATA")
                .ok()
                .and_then(|d| std::fs::read_to_string(std::path::Path::new(&d).join("secret")).ok())
                .ok_or_else(|| {
                    anyhow::anyhow!("MB_SECRET, or MB_DATA with Python's core's secret: start Python's core first")
                })?,
        };
        let python = std::env::var("MB_PYTHON_URL").ok().unwrap_or_else(|| "http://127.0.0.1:8787".into());
        let secret = secret.trim().as_bytes().to_vec();
        Ok(Arc::new(Core {
            pool,
            buckets: Buckets::default(),
            signs_as: derive(&secret, "x-mb-as/v1"),
            signs_stream: derive(&secret, "x-mb-stream-serves/v1"),
            secret,
            python,
            rust_calls: stream::Lines::at(std::env::var_os("MB_RUST_CALLS"), stream::rust_calls),
            rust_stream: stream::Lines::at(std::env::var_os("MB_RUST_STREAM"), stream::rust_stream),
            router: OnceLock::new(),
            stream_calls: Default::default(),
            themes,
            bucket: bucket::Bucket::from_env(),
            feed: feed::Feed::start(
                std::env::var("MB_DATABASE_LISTEN_URL").ok().filter(|u| !u.is_empty()).unwrap_or(database_url.into()),
            ),
        }))
    }

    /// app.py `sign`: a link's HMAC-SHA256 under the secret, its first 32 hex digits.
    fn sign(&self, message: &str) -> String {
        use hmac::Mac;
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&self.secret).expect("HMAC takes any key");
        mac.update(message.as_bytes());
        hex::encode(mac.finalize().into_bytes())[..32].to_string()
    }

    /// A blob's link, good for a day and the same all hour (app.py `media_url`).
    pub fn media_url(&self, sha: &str, name: &str) -> String {
        let exp = expiry();
        format!("/media/{sha}/{}?e={exp}&s={}", quote(name), self.sign(&format!("m:{sha}:{exp}")))
    }

    /// A page version's link (app.py `page_url`).
    pub fn page_url(&self, version: i64, path: &str) -> String {
        let exp = expiry();
        format!("/p/{version}/{exp}/{}/{}", self.sign(&format!("p:{version}:{exp}")), quote(path))
    }
}

/// app.py `expiry`: 24 to 25 hours from now, on the hour.
fn expiry() -> i64 {
    (now() as i64 / 3600 + 25) * 3600
}

/// Python's urllib `quote`: everything but letters, digits, `_.-~` and `/` as %XX of its UTF-8.
fn quote(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_dates_and_oneofs_as_python_does() {
        // each answer is typed/routes.py from_text's for the same field and text
        let field = |msg: &str, name: &str| {
            let m = pointman_types::pool().message_by_name(msg).unwrap();
            m.fields().iter().find(|f| f.name() == name).unwrap().clone()
        };
        let day = field("pointman.v1.ListTodosRequest", "day");
        assert_eq!(super::from_text(&day, "2026-12-02"), serde_json::json!({"year": 2026, "month": 12, "day": 2}));
        assert_eq!(super::from_text(&day, "2024-02-29"), serde_json::json!({"year": 2024, "month": 2, "day": 29}));
        assert_eq!(super::from_text(&day, "2026-02-30"), serde_json::json!("2026-02-30"));
        assert_eq!(super::from_text(&day, "12/02"), serde_json::json!("12/02"));
        let target = field("pointman.v1.AuditEvent", "target");
        assert_eq!(super::from_text(&target, "task_12"), serde_json::json!({"task": {"id": "task_12"}}));
        assert_eq!(super::from_text(&target, "mem_7"), serde_json::json!({"member": {"id": "mem_7"}}));
        assert_eq!(super::from_text(&target, "https://x.dev/a b"), serde_json::json!({"url": "https://x.dev/a b"}));
        assert_eq!(super::from_text(&target, "MB-12"), serde_json::json!({"url": "MB-12"}));
    }

    #[test]
    fn a_signed_call_logs_one_line_without_its_header() {
        let took = std::time::Duration::from_millis(12);
        let line = super::signed_line(&super::Method::POST, "/v1/workspaces/ws_1/jobs", 201, took, Some(&44));
        assert_eq!(line, "signed call: POST /v1/workspaces/ws_1/jobs 201 12 ms member 44");
        let refused = super::signed_line(&super::Method::POST, "/v1/workspaces/ws_1/jobs", 401, took, None);
        assert_eq!(refused, "signed call: POST /v1/workspaces/ws_1/jobs 401 12 ms member ?");
    }

    use super::*;

    #[test]
    fn nothing_written_goes_to_python_twice() {
        assert!(handed(false, false, "x").is_ok());
        let e = handed(false, true, "x").unwrap_err();
        assert_eq!((e.status, e.code), (409, "to_python"));
        for signed in [false, true] {
            let e = handed(true, signed, "x").unwrap_err();
            assert_eq!((e.status, e.code), (500, "internal"));
        }
    }

    #[test]
    fn stamps_as_python_cuts_them() {
        assert_eq!(stamp(0.0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(1_764_554_307.424_9), "2025-12-01T01:58:27.424Z");
        assert_eq!(stamp(951_782_400.5), "2000-02-29T00:00:00.500Z");
        // a fraction a hair under the next millisecond: Python's microseconds are 934_999, so .934
        assert_eq!(stamp(1_796_333_815.934_999_5), "2026-12-03T21:36:55.934Z");
        assert_eq!(stamp(1_796_997_874.063_999_4), "2026-12-11T14:04:34.063Z");
        assert_eq!(stamp(-0.25), "1969-12-31T23:59:59.750Z");
    }

    #[test]
    fn linked_cards_cut_nanoseconds_as_python_does() {
        // convert.py stamp: int(t * 1e9) nanoseconds, read to the millisecond; common.py iso rounds microseconds
        assert_eq!(stamp_ns(1_796_274_413.909), "2026-12-03T05:06:53.908Z");
        assert_eq!(stamp(1_796_274_413.909), "2026-12-03T05:06:53.909Z");
        assert_eq!(stamp_ns(1_796_274_413.755_999_8), "2026-12-03T05:06:53.755Z");
        assert_eq!(stamp_ns(1_796_274_413.0), "2026-12-03T05:06:53Z");
        assert_eq!(stamp_ns(-1.5), "1969-12-31T23:59:58.500Z");
    }

    #[test]
    fn whole_numbers_are_integers() {
        assert_eq!(ints(json!({"a": [5.0, 2.5], "b": "x"})), json!({"a": [5, 2.5], "b": "x"}));
    }

    #[test]
    fn quotes_as_urllib_does() {
        assert_eq!(quote("avatar.webp"), "avatar.webp");
        assert_eq!(quote("My Cut v2/é.mp4"), "My%20Cut%20v2/%C3%A9.mp4");
    }

    #[test]
    fn refuses_a_number_past_2_53_as_numbers_py_words_it() {
        assert_eq!(unbounded(&json!({"a": [1, 9007199254740992i64]})), None);
        let far = json!({"job": {"params": {"extension": {"ok": 1, "big": 1e20}}}});
        assert_eq!(unbounded(&far).unwrap(), "job.params.extension.big: 1e+20 is past ±2^53, the most a number may be");
        assert_eq!(
            unbounded(&json!([-9007199254740993i64])).unwrap(),
            "[0]: -9007199254740993 is past ±2^53, the most a number may be"
        );
        assert_eq!(unbounded(&json!(1.5e300)).unwrap(), "1.5e+300 is past ±2^53, the most a number may be");
    }

    #[test]
    fn every_call_has_its_door() {
        assert!(calls().contains(&"pointman.v1.ConfigService.GetConfig".to_string()));
        let doors = pointman_client::doors::doors(pointman_types::pool());
        let door = doors.iter().flat_map(|s| &s.methods).find(|m| m.method == "GetConfig").unwrap();
        assert_eq!((door.http.as_str(), door.path.as_deref()), ("GET", Some("/v1/me/config")));
        for (service, method, _) in CALLS {
            let has =
                doors.iter().filter(|s| s.service == *service).flat_map(|s| &s.methods).any(|m| m.method == *method);
            assert!(has, "{service}.{method} has no door");
        }
    }
}
