//! The protocol node and extension speak (TYPES-9; proto/pointman/extension/v1/protocol.proto): JSON-RPC 2.0 over the
//! extension's stdio, one object a line, each method's params and result its messages in protobuf's standard JSON.
//! buffa's types (`pointman::extension::v1`) are the only shape a message has here: this file only says which method
//! is which message, and splits what an extension sends into the node's notifications ([`Note`]) and requests
//! ([`Call`]). A method's name comes from its rpc's (PaneOpen is `pane.open`), and an rpc that returns Empty is a
//! notification. Lists stay open: a method, field or enum value this node doesn't know is skipped, never refused.

use buffa_types::google::protobuf as pb;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

pub use crate::types::pointman::extension::v1::*;
pub use crate::types::pointman::v1::{
    health, ChannelRef, CommandRef, MachineRef, MemberRef, PaneContent, PaneContext, PaneEdit, PaneInput, PaneRef, PostRef,
    RunRef, SignInRef,
};

/// A message read from standard JSON: a field it doesn't know is skipped, and so is an enum value (it reads as the
/// default, `*_UNSPECIFIED`), so a newer extension and an older node still talk.
pub fn decode<T: DeserializeOwned>(v: Value) -> Result<T, serde_json::Error> {
    let opts = buffa::json::JsonParseOptions::new().ignore_unknown_enum_values(true);
    buffa::json::with_json_parse_options(&opts, || serde_json::from_value(v))
}

/// A request: a message that asks something, and the message that answers it.
pub trait Request: Serialize + DeserializeOwned + Send + 'static {
    const METHOD: &'static str;
    type Response: Serialize + DeserializeOwned + Send + 'static;
}

/// A notification: sent with no id, never answered.
pub trait Notification: Serialize + DeserializeOwned + Send + 'static {
    const METHOD: &'static str;
}

macro_rules! requests {
    ($($req:ident => $name:literal, $resp:ident;)*) => {
        $(impl Request for $req {
            const METHOD: &'static str = $name;
            type Response = $resp;
        })*
        /// Every request's method, with the node's side that answers it.
        pub const REQUESTS: &[&str] = &[$($name),*];
    };
}

macro_rules! notifications {
    ($($req:ident => $name:literal;)*) => {
        $(impl Notification for $req { const METHOD: &'static str = $name; })*
        pub const NOTIFICATIONS: &[&str] = &[$($name),*];
    };
}

requests! {
    InitializeRequest => "initialize", InitializeResponse;
    ShutdownRequest => "shutdown", ShutdownResponse;
    CommandStartRequest => "command.start", CommandStartResponse;
    CommandCancelRequest => "command.cancel", CommandCancelResponse;
    PaneOpenRequest => "pane.open", PaneOpenResponse;
    PaneInputRequest => "pane.input", PaneInputResponse;
    PaneControlRequest => "pane.control", PaneControlResponse;
    SessionPrepareRequest => "session.prepare", SessionPrepareResponse;
    SessionEndedRequest => "session.ended", SessionEndedResponse;
    HealthCheckRequest => "health.check", HealthCheckResponse;
    HealthFixRequest => "health.fix", HealthFixResponse;
    CredentialsSignInRequest => "credentials.sign_in", CredentialsSignInResponse;
    CredentialsCodeRequest => "credentials.code", CredentialsCodeResponse;
    CredentialsWaitRequest => "credentials.wait", CredentialsWaitResponse;
    McpInfoRequest => "mcp.info", McpInfoResponse;
    McpListToolsRequest => "mcp.list_tools", McpListToolsResponse;
    McpCallToolRequest => "mcp.call_tool", McpCallToolResponse;
    McpStatusRequest => "mcp.status", McpStatusResponse;
    OauthStartRequest => "oauth.start", OauthStartResponse;
    OauthCallbackRequest => "oauth.callback", OauthCallbackResponse;
    SecretGetRequest => "secret.get", SecretGetResponse;
    SecretListRequest => "secret.list", SecretListResponse;
    FilesPublishRequest => "files.publish", FilesPublishResponse;
    FilesPutRequest => "files.put", FilesPutResponse;
    FilesListRequest => "files.list", FilesListResponse;
    FilesGetRequest => "files.get", FilesGetResponse;
    AgentsSessionsRequest => "agents.sessions", AgentsSessionsResponse;
    BoardPostRequest => "board.post", BoardPostResponse;
    BoardUpdateRequest => "board.update", BoardUpdateResponse;
    CoreCallRequest => "core.call", CoreCallResponse;
    OauthLoadRequest => "oauth.load", OauthLoadResponse;
    OauthSaveRequest => "oauth.save", OauthSaveResponse;
    OauthPeopleRequest => "oauth.people", OauthPeopleResponse;
    OauthSharedClientRequest => "oauth.shared_client", OauthSharedClientResponse;
    OauthTokenRequest => "oauth.token", OauthTokenResponse;
    AgentsJoinRequest => "agents.join", AgentsJoinResponse;
    AgentsSayRequest => "agents.say", AgentsSayResponse;
    AgentsInterruptRequest => "agents.interrupt", AgentsInterruptResponse;
    AgentsLeaveRequest => "agents.leave", AgentsLeaveResponse;
}

notifications! {
    PaneContextRequest => "pane.context";
    PaneCloseRequest => "pane.close";
    PaneViewersRequest => "pane.viewers";
    PaneMicRequest => "pane.mic";
    AgentsTextRequest => "agents.text";
    AgentsToolRequest => "agents.tool";
    AgentsTurnRequest => "agents.turn";
    AgentsLeftRequest => "agents.left";
    NotesChangedRequest => "notes.changed";
    SyncsChangedRequest => "syncs.changed";
    AgentRunRequest => "agent.run";
    ProgressRequest => "progress";
    OutputRequest => "output";
    DoneRequest => "done";
    FailedRequest => "failed";
    CheckpointRequest => "checkpoint";
    EventRequest => "event";
    PaneSetRequest => "pane.set";
    PaneEditRequest => "pane.edit";
    PaneTitleRequest => "pane.title";
    PaneClosedRequest => "pane.closed";
    PaneFrameRequest => "pane.frame";
    PaneAudioRequest => "pane.audio";
    PaneFlushRequest => "pane.flush";
    PaneEventRequest => "pane.event";
    PaneMessageRequest => "pane.message";
}

/// What an extension sends the node as a notification.
#[derive(Debug)]
pub enum Note {
    Progress(ProgressRequest),
    Output(OutputRequest),
    Done(DoneRequest),
    Failed(FailedRequest),
    Checkpoint(CheckpointRequest),
    Event(EventRequest),
    PaneSet(PaneSetRequest),
    PaneEdit(PaneEditRequest),
    PaneTitle(PaneTitleRequest),
    PaneClosed(PaneClosedRequest),
    PaneFrame(PaneFrameRequest),
    PaneAudio(PaneAudioRequest),
    PaneFlush(PaneFlushRequest),
    PaneEvent(PaneEventRequest),
    PaneMessage(PaneMessageRequest),
}

/// What an extension asks of the node.
#[derive(Debug)]
pub enum Call {
    SecretGet(SecretGetRequest),
    SecretList(SecretListRequest),
    FilesPublish(FilesPublishRequest),
    FilesPut(FilesPutRequest),
    FilesList(FilesListRequest),
    FilesGet(FilesGetRequest),
    AgentsSessions(AgentsSessionsRequest),
    BoardPost(BoardPostRequest),
    BoardUpdate(BoardUpdateRequest),
    CoreCall(CoreCallRequest),
    OauthLoad(OauthLoadRequest),
    OauthSave(OauthSaveRequest),
    OauthPeople(OauthPeopleRequest),
    OauthSharedClient(OauthSharedClientRequest),
    OauthToken(OauthTokenRequest),
    AgentsJoin(AgentsJoinRequest),
    AgentsSay(AgentsSayRequest),
    AgentsInterrupt(AgentsInterruptRequest),
    AgentsLeave(AgentsLeaveRequest),
}

/// The node's answer to a [`Call`].
#[derive(Debug)]
pub enum Reply {
    SecretGet(SecretGetResponse),
    SecretList(SecretListResponse),
    FilesPublish(FilesPublishResponse),
    FilesPut(FilesPutResponse),
    FilesList(FilesListResponse),
    FilesGet(FilesGetResponse),
    AgentsSessions(AgentsSessionsResponse),
    BoardPost(BoardPostResponse),
    BoardUpdate(BoardUpdateResponse),
    CoreCall(CoreCallResponse),
    OauthLoad(OauthLoadResponse),
    OauthSave(OauthSaveResponse),
    OauthPeople(OauthPeopleResponse),
    OauthSharedClient(OauthSharedClientResponse),
    OauthToken(OauthTokenResponse),
    AgentsJoin(AgentsJoinResponse),
    AgentsSay(AgentsSayResponse),
    AgentsInterrupt(AgentsInterruptResponse),
    AgentsLeave(AgentsLeaveResponse),
}

impl Reply {
    /// The answer as the extension reads it, in standard JSON.
    pub fn to_json(&self) -> Value {
        let v = match self {
            Reply::SecretGet(r) => serde_json::to_value(r),
            Reply::SecretList(r) => serde_json::to_value(r),
            Reply::FilesPublish(r) => serde_json::to_value(r),
            Reply::FilesPut(r) => serde_json::to_value(r),
            Reply::FilesList(r) => serde_json::to_value(r),
            Reply::FilesGet(r) => serde_json::to_value(r),
            Reply::AgentsSessions(r) => serde_json::to_value(r),
            Reply::BoardPost(r) => serde_json::to_value(r),
            Reply::BoardUpdate(r) => serde_json::to_value(r),
            Reply::CoreCall(r) => serde_json::to_value(r),
            Reply::OauthLoad(r) => serde_json::to_value(r),
            Reply::OauthSave(r) => serde_json::to_value(r),
            Reply::OauthPeople(r) => serde_json::to_value(r),
            Reply::OauthSharedClient(r) => serde_json::to_value(r),
            Reply::OauthToken(r) => serde_json::to_value(r),
            Reply::AgentsJoin(r) => serde_json::to_value(r),
            Reply::AgentsSay(r) => serde_json::to_value(r),
            Reply::AgentsInterrupt(r) => serde_json::to_value(r),
            Reply::AgentsLeave(r) => serde_json::to_value(r),
        };
        let mut v = v.expect("a message always encodes");
        whole_numbers(&mut v);
        v
    }
}

/// A notification from the extension, read: None for a method the node doesn't know (skipped), the reason for
/// params that aren't that method's message.
pub fn note(method: &str, params: Value) -> Result<Option<Note>, String> {
    fn read<T: DeserializeOwned>(method: &str, params: Value) -> Result<T, String> {
        decode(params).map_err(|e| format!("{method}: {e}"))
    }
    Ok(Some(match method {
        "progress" => Note::Progress(read(method, params)?),
        "output" => Note::Output(read(method, params)?),
        "done" => Note::Done(read(method, params)?),
        "failed" => Note::Failed(read(method, params)?),
        "checkpoint" => Note::Checkpoint(read(method, params)?),
        "event" => Note::Event(read(method, params)?),
        "pane.set" => Note::PaneSet(read(method, params)?),
        "pane.edit" => Note::PaneEdit(read(method, params)?),
        "pane.title" => Note::PaneTitle(read(method, params)?),
        "pane.closed" => Note::PaneClosed(read(method, params)?),
        "pane.frame" => Note::PaneFrame(read(method, params)?),
        "pane.audio" => Note::PaneAudio(read(method, params)?),
        "pane.flush" => Note::PaneFlush(read(method, params)?),
        "pane.event" => Note::PaneEvent(read(method, params)?),
        "pane.message" => Note::PaneMessage(read(method, params)?),
        _ => return Ok(None),
    }))
}

/// A request from the extension, read: None for a method the node doesn't know (answered as such), the reason for
/// params that aren't that method's message.
pub fn call(method: &str, params: Value) -> Result<Option<Call>, String> {
    fn read<T: DeserializeOwned>(method: &str, params: Value) -> Result<T, String> {
        decode(params).map_err(|e| format!("{method}: {e}"))
    }
    Ok(Some(match method {
        "secret.get" => Call::SecretGet(read(method, params)?),
        "secret.list" => Call::SecretList(read(method, params)?),
        "files.publish" => Call::FilesPublish(read(method, params)?),
        "files.put" => Call::FilesPut(read(method, params)?),
        "files.list" => Call::FilesList(read(method, params)?),
        "files.get" => Call::FilesGet(read(method, params)?),
        "agents.sessions" => Call::AgentsSessions(read(method, params)?),
        "board.post" => Call::BoardPost(read(method, params)?),
        "board.update" => Call::BoardUpdate(read(method, params)?),
        "core.call" => Call::CoreCall(read(method, params)?),
        "oauth.load" => Call::OauthLoad(read(method, params)?),
        "oauth.save" => Call::OauthSave(read(method, params)?),
        "oauth.people" => Call::OauthPeople(read(method, params)?),
        "oauth.shared_client" => Call::OauthSharedClient(read(method, params)?),
        "oauth.token" => Call::OauthToken(read(method, params)?),
        "agents.join" => Call::AgentsJoin(read(method, params)?),
        "agents.say" => Call::AgentsSay(read(method, params)?),
        "agents.interrupt" => Call::AgentsInterrupt(read(method, params)?),
        "agents.leave" => Call::AgentsLeave(read(method, params)?),
        _ => return Ok(None),
    }))
}

impl Call {
    /// Its method, for the log and for errors.
    pub fn method(&self) -> &'static str {
        match self {
            Call::SecretGet(_) => "secret.get",
            Call::SecretList(_) => "secret.list",
            Call::FilesPublish(_) => "files.publish",
            Call::FilesPut(_) => "files.put",
            Call::FilesList(_) => "files.list",
            Call::FilesGet(_) => "files.get",
            Call::AgentsSessions(_) => "agents.sessions",
            Call::BoardPost(_) => "board.post",
            Call::BoardUpdate(_) => "board.update",
            Call::CoreCall(_) => "core.call",
            Call::OauthLoad(_) => "oauth.load",
            Call::OauthSave(_) => "oauth.save",
            Call::OauthPeople(_) => "oauth.people",
            Call::OauthSharedClient(_) => "oauth.shared_client",
            Call::OauthToken(_) => "oauth.token",
            Call::AgentsJoin(_) => "agents.join",
            Call::AgentsSay(_) => "agents.say",
            Call::AgentsInterrupt(_) => "agents.interrupt",
            Call::AgentsLeave(_) => "agents.leave",
        }
    }
}

// ---- Free-form data: google.protobuf.Struct and Value, as the node's own code holds them (serde_json)

/// A JSON object as a Struct; anything else is an empty one.
pub fn to_struct(v: &Value) -> pb::Struct {
    match v {
        Value::Object(_) => serde_json::from_value(v.clone()).unwrap_or_default(),
        _ => pb::Struct::default(),
    }
}

/// A Struct as a JSON object. A Struct's numbers are all doubles, written `3.0` in standard JSON; a whole one is
/// read back as the integer it was sent as, so what an extension gives core (a result, an event) stays as it was.
pub fn from_struct(s: &pb::Struct) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or_else(|_| Value::Object(Default::default()));
    whole_numbers(&mut v);
    v
}

/// A message as the JSON line an extension reads: standard JSON, with whole numbers written as integers (a Struct's
/// numbers are all doubles, `200.0`, which a Python extension can't take for a count; a double field is just as
/// valid as `30`).
pub fn to_json<T: Serialize>(m: &T) -> Value {
    let mut v = serde_json::to_value(m).expect("a message always encodes");
    whole_numbers(&mut v);
    v
}

fn whole_numbers(v: &mut Value) {
    match v {
        Value::Number(n) => {
            if let Some(f) = n.as_f64().filter(|f| n.is_f64() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0)
            {
                *v = Value::from(f as i64);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(whole_numbers),
        Value::Object(o) => o.values_mut().for_each(whole_numbers),
        _ => {}
    }
}

/// Any JSON as a Value.
pub fn to_value(v: &Value) -> pb::Value {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// A Value as JSON.
pub fn from_value(v: &pb::Value) -> Value {
    let mut v = serde_json::to_value(v).unwrap_or(Value::Null);
    whole_numbers(&mut v);
    v
}

/// A PaneInput from the flat object an app sends or the node makes: its `kind`, and everything else in `fields`.
pub fn input_of(v: &Value) -> PaneInput {
    let kind = v.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
    let mut rest = v.as_object().cloned().unwrap_or_default();
    rest.remove("kind");
    PaneInput { kind, fields: to_struct(&Value::Object(rest)).into(), ..Default::default() }
}

/// A PaneInput as the flat object the apps' and the tests' side writes: `kind` and its fields together.
pub fn input_json(i: &PaneInput) -> Value {
    let mut o = i.fields.as_option().map(from_struct).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    o.insert("kind".into(), Value::String(i.kind.clone()));
    Value::Object(o)
}

// ---- References (TYPES-20): the node holds a pane's, a command's and a run's id as its text, a channel's and a post's
// as its number, a person or agent by handle (a MemberRef's name)

pub fn pane_id(id: &str) -> PaneRef {
    PaneRef { id: id.to_string(), ..Default::default() }
}

pub fn run_id(n: i64) -> RunRef {
    RunRef { id: format!("run_{n}"), ..Default::default() }
}

/// `run_6296`, the run's number.
pub fn run_number(r: &RunRef) -> Option<i64> {
    r.id.strip_prefix("run_")?.parse().ok().filter(|n| *n > 0)
}

pub fn command_id(id: &str) -> CommandRef {
    CommandRef { id: id.to_string(), ..Default::default() }
}

pub fn member(handle: &str) -> MemberRef {
    MemberRef { name: handle.trim_start_matches('@').to_string(), ..Default::default() }
}

/// A person's or agent's handle: the reference's name, when it has one.
pub fn handle_of(m: &MemberRef) -> Option<&str> {
    Some(m.name.as_str()).filter(|n| !n.is_empty())
}

/// `ch_5918`, the channel's number.
pub fn channel_number(c: &ChannelRef) -> Option<i64> {
    c.id.strip_prefix("ch_")?.parse().ok().filter(|n| *n > 0)
}

pub fn channel_id(n: i64) -> ChannelRef {
    ChannelRef { id: format!("ch_{n}"), ..Default::default() }
}

pub fn post_id(n: i64) -> PostRef {
    PostRef { id: format!("post_{n}"), ..Default::default() }
}

/// `post_19450`, the post's number.
pub fn post_number(p: &PostRef) -> Option<i64> {
    p.id.strip_prefix("post_")?.parse().ok().filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn same<T: Serialize + DeserializeOwned>(what: &str, wire: &Value) {
        let msg: T = serde_json::from_value(wire.clone()).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(&serde_json::to_value(&msg).unwrap(), wire, "{what}: written back as it was read");
    }

    /// Which messages a method's params and result are: every one of the 64, from the same table the node speaks.
    fn check(method: &str, params: &Value, result: Option<&Value>) -> bool {
        let r = |what: &str| format!("{method} {what}");
        match method {
            "initialize" => {
                same::<InitializeRequest>(&r("params"), params);
                same::<InitializeResponse>(&r("result"), result.expect("an answer"));
            }
            "shutdown" => {
                same::<ShutdownRequest>(&r("params"), params);
                same::<ShutdownResponse>(&r("result"), result.expect("an answer"));
            }
            "command.start" => {
                same::<CommandStartRequest>(&r("params"), params);
                same::<CommandStartResponse>(&r("result"), result.expect("an answer"));
            }
            "command.cancel" => {
                same::<CommandCancelRequest>(&r("params"), params);
                same::<CommandCancelResponse>(&r("result"), result.expect("an answer"));
            }
            "pane.open" => {
                same::<PaneOpenRequest>(&r("params"), params);
                same::<PaneOpenResponse>(&r("result"), result.expect("an answer"));
            }
            "pane.input" => {
                same::<PaneInputRequest>(&r("params"), params);
                same::<PaneInputResponse>(&r("result"), result.expect("an answer"));
            }
            "pane.control" => {
                same::<PaneControlRequest>(&r("params"), params);
                same::<PaneControlResponse>(&r("result"), result.expect("an answer"));
            }
            "pane.context" => same::<PaneContextRequest>(&r("params"), params),
            "pane.close" => same::<PaneCloseRequest>(&r("params"), params),
            "pane.viewers" => same::<PaneViewersRequest>(&r("params"), params),
            "pane.mic" => same::<PaneMicRequest>(&r("params"), params),
            "session.prepare" => {
                same::<SessionPrepareRequest>(&r("params"), params);
                same::<SessionPrepareResponse>(&r("result"), result.expect("an answer"));
            }
            "session.ended" => {
                same::<SessionEndedRequest>(&r("params"), params);
                same::<SessionEndedResponse>(&r("result"), result.expect("an answer"));
            }
            "health.check" => {
                same::<HealthCheckRequest>(&r("params"), params);
                same::<HealthCheckResponse>(&r("result"), result.expect("an answer"));
            }
            "health.fix" => {
                same::<HealthFixRequest>(&r("params"), params);
                same::<HealthFixResponse>(&r("result"), result.expect("an answer"));
            }
            "credentials.sign_in" => {
                same::<CredentialsSignInRequest>(&r("params"), params);
                same::<CredentialsSignInResponse>(&r("result"), result.expect("an answer"));
            }
            "credentials.code" => {
                same::<CredentialsCodeRequest>(&r("params"), params);
                same::<CredentialsCodeResponse>(&r("result"), result.expect("an answer"));
            }
            "credentials.wait" => {
                same::<CredentialsWaitRequest>(&r("params"), params);
                same::<CredentialsWaitResponse>(&r("result"), result.expect("an answer"));
            }
            "mcp.info" => {
                same::<McpInfoRequest>(&r("params"), params);
                same::<McpInfoResponse>(&r("result"), result.expect("an answer"));
            }
            "mcp.list_tools" => {
                same::<McpListToolsRequest>(&r("params"), params);
                same::<McpListToolsResponse>(&r("result"), result.expect("an answer"));
            }
            "mcp.call_tool" => {
                same::<McpCallToolRequest>(&r("params"), params);
                same::<McpCallToolResponse>(&r("result"), result.expect("an answer"));
            }
            "mcp.status" => {
                same::<McpStatusRequest>(&r("params"), params);
                same::<McpStatusResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.start" => {
                same::<OauthStartRequest>(&r("params"), params);
                same::<OauthStartResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.callback" => {
                same::<OauthCallbackRequest>(&r("params"), params);
                same::<OauthCallbackResponse>(&r("result"), result.expect("an answer"));
            }
            "agents.text" => same::<AgentsTextRequest>(&r("params"), params),
            "agents.tool" => same::<AgentsToolRequest>(&r("params"), params),
            "agents.turn" => same::<AgentsTurnRequest>(&r("params"), params),
            "agents.left" => same::<AgentsLeftRequest>(&r("params"), params),
            "notes.changed" => same::<NotesChangedRequest>(&r("params"), params),
            "syncs.changed" => same::<SyncsChangedRequest>(&r("params"), params),
            "agent.run" => same::<AgentRunRequest>(&r("params"), params),
            "progress" => same::<ProgressRequest>(&r("params"), params),
            "output" => same::<OutputRequest>(&r("params"), params),
            "done" => same::<DoneRequest>(&r("params"), params),
            "failed" => same::<FailedRequest>(&r("params"), params),
            "checkpoint" => same::<CheckpointRequest>(&r("params"), params),
            "event" => same::<EventRequest>(&r("params"), params),
            "pane.set" => same::<PaneSetRequest>(&r("params"), params),
            "pane.edit" => same::<PaneEditRequest>(&r("params"), params),
            "pane.title" => same::<PaneTitleRequest>(&r("params"), params),
            "pane.closed" => same::<PaneClosedRequest>(&r("params"), params),
            "pane.frame" => same::<PaneFrameRequest>(&r("params"), params),
            "pane.audio" => same::<PaneAudioRequest>(&r("params"), params),
            "pane.flush" => same::<PaneFlushRequest>(&r("params"), params),
            "pane.event" => same::<PaneEventRequest>(&r("params"), params),
            "pane.message" => same::<PaneMessageRequest>(&r("params"), params),
            "secret.get" => {
                same::<SecretGetRequest>(&r("params"), params);
                same::<SecretGetResponse>(&r("result"), result.expect("an answer"));
            }
            "secret.list" => {
                same::<SecretListRequest>(&r("params"), params);
                same::<SecretListResponse>(&r("result"), result.expect("an answer"));
            }
            "files.publish" => {
                same::<FilesPublishRequest>(&r("params"), params);
                same::<FilesPublishResponse>(&r("result"), result.expect("an answer"));
            }
            "files.put" => {
                same::<FilesPutRequest>(&r("params"), params);
                same::<FilesPutResponse>(&r("result"), result.expect("an answer"));
            }
            "files.list" => {
                same::<FilesListRequest>(&r("params"), params);
                same::<FilesListResponse>(&r("result"), result.expect("an answer"));
            }
            "files.get" => {
                same::<FilesGetRequest>(&r("params"), params);
                same::<FilesGetResponse>(&r("result"), result.expect("an answer"));
            }
            "agents.sessions" => {
                same::<AgentsSessionsRequest>(&r("params"), params);
                same::<AgentsSessionsResponse>(&r("result"), result.expect("an answer"));
            }
            "board.post" => {
                same::<BoardPostRequest>(&r("params"), params);
                same::<BoardPostResponse>(&r("result"), result.expect("an answer"));
            }
            "board.update" => {
                same::<BoardUpdateRequest>(&r("params"), params);
                same::<BoardUpdateResponse>(&r("result"), result.expect("an answer"));
            }
            "core.call" => {
                same::<CoreCallRequest>(&r("params"), params);
                same::<CoreCallResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.load" => {
                same::<OauthLoadRequest>(&r("params"), params);
                same::<OauthLoadResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.save" => {
                same::<OauthSaveRequest>(&r("params"), params);
                same::<OauthSaveResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.people" => {
                same::<OauthPeopleRequest>(&r("params"), params);
                same::<OauthPeopleResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.shared_client" => {
                same::<OauthSharedClientRequest>(&r("params"), params);
                same::<OauthSharedClientResponse>(&r("result"), result.expect("an answer"));
            }
            "oauth.token" => {
                same::<OauthTokenRequest>(&r("params"), params);
                same::<OauthTokenResponse>(&r("result"), result.expect("an answer"));
            }
            "agents.join" => {
                same::<AgentsJoinRequest>(&r("params"), params);
                same::<AgentsJoinResponse>(&r("result"), result.expect("an answer"));
            }
            "agents.say" => {
                same::<AgentsSayRequest>(&r("params"), params);
                same::<AgentsSayResponse>(&r("result"), result.expect("an answer"));
            }
            "agents.interrupt" => {
                same::<AgentsInterruptRequest>(&r("params"), params);
                same::<AgentsInterruptResponse>(&r("result"), result.expect("an answer"));
            }
            "agents.leave" => {
                same::<AgentsLeaveRequest>(&r("params"), params);
                same::<AgentsLeaveResponse>(&r("result"), result.expect("an answer"));
            }
            _ => return false,
        }
        true
    }

    #[test]
    fn every_fixture_reads_into_its_messages_and_writes_back_equal() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/extension");
        let mut seen = BTreeSet::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let fixture: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let method = fixture["method"].as_str().unwrap().to_string();
            assert_eq!(path.file_stem().unwrap().to_str().unwrap(), method, "a fixture is named for its method");
            assert!(check(&method, &fixture["params"], fixture.get("result")), "{method} isn't a method here");
            seen.insert(method);
        }
        let known: BTreeSet<String> = REQUESTS.iter().chain(NOTIFICATIONS).map(|m| m.to_string()).collect();
        assert_eq!(seen, known, "one fixture for each method");
        assert_eq!(known.len(), 65);
    }

    #[test]
    fn a_method_is_its_rpcs_name_in_the_proto() {
        let pool = crate::types::pool();
        let mut rpcs = BTreeSet::new();
        for service in ["pointman.extension.v1.ExtensionProcessService", "pointman.extension.v1.ExtensionHostService"] {
            let sd = pool.service_by_name(service).unwrap_or_else(|| panic!("{service}"));
            for m in sd.methods() {
                let name = m.name();
                let mut snake = String::new();
                for (i, c) in name.chars().enumerate() {
                    if c.is_uppercase() && i > 0 {
                        snake.push('_');
                    }
                    snake.extend(c.to_lowercase());
                }
                rpcs.insert(snake.replacen('_', ".", 1));
            }
        }
        let known: BTreeSet<String> = REQUESTS.iter().chain(NOTIFICATIONS).map(|m| m.to_string()).collect();
        assert_eq!(rpcs, known);
    }

    #[test]
    fn what_the_node_doesnt_know_is_skipped() {
        assert!(note("pane.patch", serde_json::json!({"pane": {"id": "p"}, "patch": []})).unwrap().is_none());
        assert!(call("things.nobody.made", serde_json::json!({})).unwrap().is_none());
        let n = note("progress", serde_json::json!({"command": {"id": "r"}, "added_in_2027": 1, "fraction": 0.5})).unwrap();
        assert!(matches!(n, Some(Note::Progress(p)) if p.fraction == Some(0.5)));
        let r: OutputRequest = decode(serde_json::json!({"command": {"id": "r"}, "role": "ROLE_FUTURE"})).unwrap();
        assert_eq!(r.role.to_i32(), 0, "an enum value it doesn't know reads as unspecified");
        // both in one message, and the rest kept (TYPES-22)
        let r: OutputRequest =
            decode(serde_json::json!({"path": "a.png", "role": "ROLE_FUTURE", "added_in_2027": 1})).unwrap();
        assert_eq!((r.path.as_str(), r.role.to_i32()), ("a.png", 0));
    }
}
