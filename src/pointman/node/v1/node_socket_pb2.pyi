from google.protobuf import struct_pb2 as _struct_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import stream_pb2 as _stream_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class SocketFailure(_message.Message):
    __slots__ = ("error", "code")
    ERROR_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    error: str
    code: str
    def __init__(self, error: _Optional[str] = ..., code: _Optional[str] = ...) -> None: ...

class SocketEmptyRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class SocketHandleRequest(_message.Message):
    __slots__ = ("agent",)
    AGENT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class SocketNodeHealthAnswer(_message.Message):
    __slots__ = ("ok", "parts")
    OK_FIELD_NUMBER: _ClassVar[int]
    PARTS_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    parts: _containers.RepeatedCompositeFieldContainer[SocketHealthPart]
    def __init__(self, ok: _Optional[bool] = ..., parts: _Optional[_Iterable[_Union[SocketHealthPart, _Mapping]]] = ...) -> None: ...

class SocketHealthPart(_message.Message):
    __slots__ = ("id", "kind", "parent", "name", "version", "latest", "state", "needs", "why", "used_for", "want")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    LATEST_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    NEEDS_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    USED_FOR_FIELD_NUMBER: _ClassVar[int]
    WANT_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: str
    parent: str
    name: str
    version: str
    latest: str
    state: str
    needs: _containers.RepeatedScalarFieldContainer[str]
    why: str
    used_for: str
    want: str
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., parent: _Optional[str] = ..., name: _Optional[str] = ..., version: _Optional[str] = ..., latest: _Optional[str] = ..., state: _Optional[str] = ..., needs: _Optional[_Iterable[str]] = ..., why: _Optional[str] = ..., used_for: _Optional[str] = ..., want: _Optional[str] = ...) -> None: ...

class SocketNodeExtensionsAnswer(_message.Message):
    __slots__ = ("extensions",)
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    extensions: _struct_pb2.ListValue
    def __init__(self, extensions: _Optional[_Union[_struct_pb2.ListValue, _Mapping]] = ...) -> None: ...

class SocketNodeFixRequest(_message.Message):
    __slots__ = ("part", "action")
    PART_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    part: str
    action: str
    def __init__(self, part: _Optional[str] = ..., action: _Optional[str] = ...) -> None: ...

class SocketNodeFixAnswer(_message.Message):
    __slots__ = ("ok", "message", "url", "signed_in")
    OK_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    SIGNED_IN_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    message: str
    url: str
    signed_in: bool
    def __init__(self, ok: _Optional[bool] = ..., message: _Optional[str] = ..., url: _Optional[str] = ..., signed_in: _Optional[bool] = ...) -> None: ...

class SocketNodeGcRequest(_message.Message):
    __slots__ = ("dry_run",)
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    dry_run: bool
    def __init__(self, dry_run: _Optional[bool] = ...) -> None: ...

class SocketNodeGcPlanAnswer(_message.Message):
    __slots__ = ("ok", "dry_run", "plan", "despawned_known", "uv")
    OK_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    PLAN_FIELD_NUMBER: _ClassVar[int]
    DESPAWNED_KNOWN_FIELD_NUMBER: _ClassVar[int]
    UV_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    dry_run: bool
    plan: _containers.RepeatedCompositeFieldContainer[SocketGcItem]
    despawned_known: bool
    uv: str
    def __init__(self, ok: _Optional[bool] = ..., dry_run: _Optional[bool] = ..., plan: _Optional[_Iterable[_Union[SocketGcItem, _Mapping]]] = ..., despawned_known: _Optional[bool] = ..., uv: _Optional[str] = ...) -> None: ...

class SocketNodeGcAnswer(_message.Message):
    __slots__ = ("ok", "dry_run", "plan", "despawned_known", "stopped", "stopped_mb", "removed", "removed_mb", "kinds", "uv")
    class KindsEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: SocketGcTotal
        def __init__(self, key: _Optional[str] = ..., value: _Optional[_Union[SocketGcTotal, _Mapping]] = ...) -> None: ...
    OK_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    PLAN_FIELD_NUMBER: _ClassVar[int]
    DESPAWNED_KNOWN_FIELD_NUMBER: _ClassVar[int]
    STOPPED_FIELD_NUMBER: _ClassVar[int]
    STOPPED_MB_FIELD_NUMBER: _ClassVar[int]
    REMOVED_FIELD_NUMBER: _ClassVar[int]
    REMOVED_MB_FIELD_NUMBER: _ClassVar[int]
    KINDS_FIELD_NUMBER: _ClassVar[int]
    UV_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    dry_run: bool
    plan: _containers.RepeatedCompositeFieldContainer[SocketGcItem]
    despawned_known: bool
    stopped: int
    stopped_mb: float
    removed: int
    removed_mb: float
    kinds: _containers.MessageMap[str, SocketGcTotal]
    uv: str
    def __init__(self, ok: _Optional[bool] = ..., dry_run: _Optional[bool] = ..., plan: _Optional[_Iterable[_Union[SocketGcItem, _Mapping]]] = ..., despawned_known: _Optional[bool] = ..., stopped: _Optional[int] = ..., stopped_mb: _Optional[float] = ..., removed: _Optional[int] = ..., removed_mb: _Optional[float] = ..., kinds: _Optional[_Mapping[str, SocketGcTotal]] = ..., uv: _Optional[str] = ...) -> None: ...

class SocketGcItem(_message.Message):
    __slots__ = ("stop", "remove", "keep", "delete", "pid", "udid", "mb", "why", "kind")
    STOP_FIELD_NUMBER: _ClassVar[int]
    REMOVE_FIELD_NUMBER: _ClassVar[int]
    KEEP_FIELD_NUMBER: _ClassVar[int]
    DELETE_FIELD_NUMBER: _ClassVar[int]
    PID_FIELD_NUMBER: _ClassVar[int]
    UDID_FIELD_NUMBER: _ClassVar[int]
    MB_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    stop: str
    remove: str
    keep: str
    delete: str
    pid: int
    udid: str
    mb: float
    why: str
    kind: str
    def __init__(self, stop: _Optional[str] = ..., remove: _Optional[str] = ..., keep: _Optional[str] = ..., delete: _Optional[str] = ..., pid: _Optional[int] = ..., udid: _Optional[str] = ..., mb: _Optional[float] = ..., why: _Optional[str] = ..., kind: _Optional[str] = ...) -> None: ...

class SocketGcTotal(_message.Message):
    __slots__ = ("n", "mb")
    N_FIELD_NUMBER: _ClassVar[int]
    MB_FIELD_NUMBER: _ClassVar[int]
    n: int
    mb: float
    def __init__(self, n: _Optional[int] = ..., mb: _Optional[float] = ...) -> None: ...

class SocketSessionListAnswer(_message.Message):
    __slots__ = ("ok", "sessions")
    OK_FIELD_NUMBER: _ClassVar[int]
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    sessions: _containers.RepeatedCompositeFieldContainer[SocketSessionSummary]
    def __init__(self, ok: _Optional[bool] = ..., sessions: _Optional[_Iterable[_Union[SocketSessionSummary, _Mapping]]] = ...) -> None: ...

class SocketSessionSummary(_message.Message):
    __slots__ = ("agent", "pane", "state", "since", "state_since")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    STATE_SINCE_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    pane: str
    state: str
    since: float
    state_since: float
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., pane: _Optional[str] = ..., state: _Optional[str] = ..., since: _Optional[float] = ..., state_since: _Optional[float] = ...) -> None: ...

class SocketSessionStartRequest(_message.Message):
    __slots__ = ("agent", "folder", "argv", "env", "label")
    class EnvEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    AGENT_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    ARGV_FIELD_NUMBER: _ClassVar[int]
    ENV_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    folder: str
    argv: _containers.RepeatedScalarFieldContainer[str]
    env: _containers.ScalarMap[str, str]
    label: str
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., folder: _Optional[str] = ..., argv: _Optional[_Iterable[str]] = ..., env: _Optional[_Mapping[str, str]] = ..., label: _Optional[str] = ...) -> None: ...

class SocketSessionStartAnswer(_message.Message):
    __slots__ = ("ok", "pane", "state", "existing", "question", "hooked")
    OK_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    EXISTING_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    HOOKED_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    pane: str
    state: str
    existing: bool
    question: str
    hooked: bool
    def __init__(self, ok: _Optional[bool] = ..., pane: _Optional[str] = ..., state: _Optional[str] = ..., existing: _Optional[bool] = ..., question: _Optional[str] = ..., hooked: _Optional[bool] = ...) -> None: ...

class SocketSessionStatusAnswer(_message.Message):
    __slots__ = ("ok", "pane", "state")
    OK_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    pane: str
    state: str
    def __init__(self, ok: _Optional[bool] = ..., pane: _Optional[str] = ..., state: _Optional[str] = ...) -> None: ...

class SocketSessionPromptRequest(_message.Message):
    __slots__ = ("agent", "text")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    text: str
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., text: _Optional[str] = ...) -> None: ...

class SocketSessionPromptAnswer(_message.Message):
    __slots__ = ("ok", "state")
    OK_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    state: str
    def __init__(self, ok: _Optional[bool] = ..., state: _Optional[str] = ...) -> None: ...

class SocketSessionScreenRequest(_message.Message):
    __slots__ = ("pane",)
    PANE_FIELD_NUMBER: _ClassVar[int]
    pane: str
    def __init__(self, pane: _Optional[str] = ...) -> None: ...

class SocketSessionScreenAnswer(_message.Message):
    __slots__ = ("ok", "screen", "state", "cols", "rows", "paste")
    OK_FIELD_NUMBER: _ClassVar[int]
    SCREEN_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    COLS_FIELD_NUMBER: _ClassVar[int]
    ROWS_FIELD_NUMBER: _ClassVar[int]
    PASTE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    screen: str
    state: str
    cols: int
    rows: int
    paste: bool
    def __init__(self, ok: _Optional[bool] = ..., screen: _Optional[str] = ..., state: _Optional[str] = ..., cols: _Optional[int] = ..., rows: _Optional[int] = ..., paste: _Optional[bool] = ...) -> None: ...

class SocketSessionKeysRequest(_message.Message):
    __slots__ = ("pane", "keys")
    PANE_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    pane: str
    keys: str
    def __init__(self, pane: _Optional[str] = ..., keys: _Optional[str] = ...) -> None: ...

class SocketSessionKeysAnswer(_message.Message):
    __slots__ = ("ok", "state")
    OK_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    state: str
    def __init__(self, ok: _Optional[bool] = ..., state: _Optional[str] = ...) -> None: ...

class SocketSessionStopAnswer(_message.Message):
    __slots__ = ("ok", "stopped")
    OK_FIELD_NUMBER: _ClassVar[int]
    STOPPED_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    stopped: bool
    def __init__(self, ok: _Optional[bool] = ..., stopped: _Optional[bool] = ...) -> None: ...

class SocketSessionReportRequest(_message.Message):
    __slots__ = ("report",)
    REPORT_FIELD_NUMBER: _ClassVar[int]
    report: SocketHookReport
    def __init__(self, report: _Optional[_Union[SocketHookReport, _Mapping]] = ...) -> None: ...

class SocketSessionReportAnswer(_message.Message):
    __slots__ = ("ok", "applied")
    OK_FIELD_NUMBER: _ClassVar[int]
    APPLIED_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    applied: bool
    def __init__(self, ok: _Optional[bool] = ..., applied: _Optional[bool] = ...) -> None: ...

class SocketHookReport(_message.Message):
    __slots__ = ("event", "session_id", "seq", "cwd", "source", "reason", "notification", "message", "error", "error_text", "tool", "subagent", "pane", "pid")
    EVENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    CWD_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    NOTIFICATION_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    ERROR_TEXT_FIELD_NUMBER: _ClassVar[int]
    TOOL_FIELD_NUMBER: _ClassVar[int]
    SUBAGENT_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    PID_FIELD_NUMBER: _ClassVar[int]
    event: str
    session_id: str
    seq: int
    cwd: str
    source: str
    reason: str
    notification: str
    message: str
    error: str
    error_text: str
    tool: str
    subagent: str
    pane: str
    pid: int
    def __init__(self, event: _Optional[str] = ..., session_id: _Optional[str] = ..., seq: _Optional[int] = ..., cwd: _Optional[str] = ..., source: _Optional[str] = ..., reason: _Optional[str] = ..., notification: _Optional[str] = ..., message: _Optional[str] = ..., error: _Optional[str] = ..., error_text: _Optional[str] = ..., tool: _Optional[str] = ..., subagent: _Optional[str] = ..., pane: _Optional[str] = ..., pid: _Optional[int] = ...) -> None: ...

class SocketSessionChannelRequest(_message.Message):
    __slots__ = ("agent", "channel")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class SocketSessionChannelAnswer(_message.Message):
    __slots__ = ("ok", "moved")
    OK_FIELD_NUMBER: _ClassVar[int]
    MOVED_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    moved: bool
    def __init__(self, ok: _Optional[bool] = ..., moved: _Optional[bool] = ...) -> None: ...

class SocketAgentMoveRequest(_message.Message):
    __slots__ = ("agent", "session_id", "model", "mcp", "mcp_servers", "mcp_records", "permissions", "fresh", "folder")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    MCP_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    MCP_RECORDS_FIELD_NUMBER: _ClassVar[int]
    PERMISSIONS_FIELD_NUMBER: _ClassVar[int]
    FRESH_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    session_id: str
    model: str
    mcp: str
    mcp_servers: _containers.RepeatedScalarFieldContainer[str]
    mcp_records: _struct_pb2.ListValue
    permissions: _containers.RepeatedScalarFieldContainer[str]
    fresh: bool
    folder: str
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., session_id: _Optional[str] = ..., model: _Optional[str] = ..., mcp: _Optional[str] = ..., mcp_servers: _Optional[_Iterable[str]] = ..., mcp_records: _Optional[_Union[_struct_pb2.ListValue, _Mapping]] = ..., permissions: _Optional[_Iterable[str]] = ..., fresh: _Optional[bool] = ..., folder: _Optional[str] = ...) -> None: ...

class SocketAgentMoveInNodeAnswer(_message.Message):
    __slots__ = ("ok", "machine", "state", "pane")
    OK_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    machine: _refs_pb2.MachineRef
    state: str
    pane: str
    def __init__(self, ok: _Optional[bool] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., state: _Optional[str] = ..., pane: _Optional[str] = ...) -> None: ...

class SocketAgentMoveCheckAnswer(_message.Message):
    __slots__ = ("ok", "machine", "session_id", "folder", "state", "pid", "servers", "left_out")
    OK_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PID_FIELD_NUMBER: _ClassVar[int]
    SERVERS_FIELD_NUMBER: _ClassVar[int]
    LEFT_OUT_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    machine: _refs_pb2.MachineRef
    session_id: str
    folder: str
    state: str
    pid: int
    servers: _containers.RepeatedScalarFieldContainer[str]
    left_out: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, ok: _Optional[bool] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., session_id: _Optional[str] = ..., folder: _Optional[str] = ..., state: _Optional[str] = ..., pid: _Optional[int] = ..., servers: _Optional[_Iterable[str]] = ..., left_out: _Optional[_Iterable[str]] = ...) -> None: ...

class SocketAgentMoveStatusAnswer(_message.Message):
    __slots__ = ("ok", "agent", "state", "new_pane", "why", "steps", "machine")
    OK_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    NEW_PANE_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    agent: _refs_pb2.MemberRef
    state: str
    new_pane: str
    why: str
    steps: _containers.RepeatedCompositeFieldContainer[SocketMoveStep]
    machine: _refs_pb2.MachineRef
    def __init__(self, ok: _Optional[bool] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[str] = ..., new_pane: _Optional[str] = ..., why: _Optional[str] = ..., steps: _Optional[_Iterable[_Union[SocketMoveStep, _Mapping]]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class SocketMoveStep(_message.Message):
    __slots__ = ("at", "text")
    AT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    at: float
    text: str
    def __init__(self, at: _Optional[float] = ..., text: _Optional[str] = ...) -> None: ...

class SocketAgentMoveCancelAnswer(_message.Message):
    __slots__ = ("ok", "cancelled", "state")
    OK_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    cancelled: bool
    state: str
    def __init__(self, ok: _Optional[bool] = ..., cancelled: _Optional[bool] = ..., state: _Optional[str] = ...) -> None: ...

class SocketAgentRestartRequest(_message.Message):
    __slots__ = ("agents", "dry_run", "outdated")
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    OUTDATED_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    dry_run: bool
    outdated: bool
    def __init__(self, agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., dry_run: _Optional[bool] = ..., outdated: _Optional[bool] = ...) -> None: ...

class SocketAgentRestartCancelRequest(_message.Message):
    __slots__ = ("agents",)
    AGENTS_FIELD_NUMBER: _ClassVar[int]
    agents: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    def __init__(self, agents: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ...) -> None: ...

class SocketAgentRestartAnswer(_message.Message):
    __slots__ = ("ok", "build", "dry_run", "sessions")
    OK_FIELD_NUMBER: _ClassVar[int]
    BUILD_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    build: str
    dry_run: bool
    sessions: _containers.RepeatedCompositeFieldContainer[SocketRestartPlan]
    def __init__(self, ok: _Optional[bool] = ..., build: _Optional[str] = ..., dry_run: _Optional[bool] = ..., sessions: _Optional[_Iterable[_Union[SocketRestartPlan, _Mapping]]] = ...) -> None: ...

class SocketRestartPlan(_message.Message):
    __slots__ = ("agent", "pane", "state", "will", "why", "current")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    WILL_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    CURRENT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    pane: str
    state: str
    will: str
    why: str
    current: bool
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., pane: _Optional[str] = ..., state: _Optional[str] = ..., will: _Optional[str] = ..., why: _Optional[str] = ..., current: _Optional[bool] = ...) -> None: ...

class SocketAgentRestartStatusAnswer(_message.Message):
    __slots__ = ("ok", "build", "restarts")
    OK_FIELD_NUMBER: _ClassVar[int]
    BUILD_FIELD_NUMBER: _ClassVar[int]
    RESTARTS_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    build: str
    restarts: _containers.RepeatedCompositeFieldContainer[SocketRestartState]
    def __init__(self, ok: _Optional[bool] = ..., build: _Optional[str] = ..., restarts: _Optional[_Iterable[_Union[SocketRestartState, _Mapping]]] = ...) -> None: ...

class SocketRestartState(_message.Message):
    __slots__ = ("agent", "state", "waiting_on", "pane", "why", "asked", "at")
    AGENT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    ASKED_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    agent: _refs_pb2.MemberRef
    state: str
    waiting_on: str
    pane: str
    why: str
    asked: float
    at: float
    def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[str] = ..., waiting_on: _Optional[str] = ..., pane: _Optional[str] = ..., why: _Optional[str] = ..., asked: _Optional[float] = ..., at: _Optional[float] = ...) -> None: ...

class SocketAgentRestartCancelAnswer(_message.Message):
    __slots__ = ("ok", "cancelled")
    OK_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    cancelled: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, ok: _Optional[bool] = ..., cancelled: _Optional[_Iterable[str]] = ...) -> None: ...

class SocketExtCallRequest(_message.Message):
    __slots__ = ("extension", "kind", "params")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARAMS_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    kind: str
    params: _struct_pb2.Value
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., kind: _Optional[str] = ..., params: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class SocketExtCallAnswer(_message.Message):
    __slots__ = ("ok", "result")
    OK_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    result: _struct_pb2.Value
    def __init__(self, ok: _Optional[bool] = ..., result: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...

class SocketExtWaitRequest(_message.Message):
    __slots__ = ("extension", "event", "key", "since", "timeout")
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_FIELD_NUMBER: _ClassVar[int]
    extension: _refs_pb2.ExtensionRef
    event: str
    key: str
    since: float
    timeout: float
    def __init__(self, extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., event: _Optional[str] = ..., key: _Optional[str] = ..., since: _Optional[float] = ..., timeout: _Optional[float] = ...) -> None: ...

class SocketExtWaitAnswer(_message.Message):
    __slots__ = ("ok", "data", "timeout")
    OK_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_FIELD_NUMBER: _ClassVar[int]
    ok: bool
    data: _struct_pb2.Value
    timeout: bool
    def __init__(self, ok: _Optional[bool] = ..., data: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., timeout: _Optional[bool] = ...) -> None: ...

class SocketPersonAskRequest(_message.Message):
    __slots__ = ("command", "summary", "routes", "limit", "kind", "lasts", "tell_pending")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    ROUTES_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    LASTS_FIELD_NUMBER: _ClassVar[int]
    TELL_PENDING_FIELD_NUMBER: _ClassVar[int]
    command: str
    summary: str
    routes: _containers.RepeatedCompositeFieldContainer[SocketRoute]
    limit: int
    kind: str
    lasts: int
    tell_pending: bool
    def __init__(self, command: _Optional[str] = ..., summary: _Optional[str] = ..., routes: _Optional[_Iterable[_Union[SocketRoute, _Mapping]]] = ..., limit: _Optional[int] = ..., kind: _Optional[str] = ..., lasts: _Optional[int] = ..., tell_pending: _Optional[bool] = ...) -> None: ...

class SocketRoute(_message.Message):
    __slots__ = ("method", "path")
    METHOD_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    method: str
    path: str
    def __init__(self, method: _Optional[str] = ..., path: _Optional[str] = ...) -> None: ...

class SocketPersonAskAnswer(_message.Message):
    __slots__ = ("approval", "state", "ends_at")
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ENDS_AT_FIELD_NUMBER: _ClassVar[int]
    approval: str
    state: str
    ends_at: str
    def __init__(self, approval: _Optional[str] = ..., state: _Optional[str] = ..., ends_at: _Optional[str] = ...) -> None: ...

class SocketPersonCallRequest(_message.Message):
    __slots__ = ("method", "path", "body")
    METHOD_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    method: str
    path: str
    body: str
    def __init__(self, method: _Optional[str] = ..., path: _Optional[str] = ..., body: _Optional[str] = ...) -> None: ...

class SocketPersonCallAnswer(_message.Message):
    __slots__ = ("status", "body")
    STATUS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    status: int
    body: str
    def __init__(self, status: _Optional[int] = ..., body: _Optional[str] = ...) -> None: ...

class SocketCallRequest(_message.Message):
    __slots__ = ("id", "headers", "body")
    class HeadersEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    HEADERS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    id: _struct_pb2.Value
    headers: _containers.ScalarMap[str, str]
    body: str
    def __init__(self, id: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., headers: _Optional[_Mapping[str, str]] = ..., body: _Optional[str] = ...) -> None: ...

class SocketCallAnswer(_message.Message):
    __slots__ = ("id", "status", "body", "error")
    ID_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    id: _struct_pb2.Value
    status: int
    body: str
    error: str
    def __init__(self, id: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., status: _Optional[int] = ..., body: _Optional[str] = ..., error: _Optional[str] = ...) -> None: ...

class SocketUpdateRequest(_message.Message):
    __slots__ = ("id", "update")
    ID_FIELD_NUMBER: _ClassVar[int]
    UPDATE_FIELD_NUMBER: _ClassVar[int]
    id: _struct_pb2.Value
    update: SocketOfferChange
    def __init__(self, id: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., update: _Optional[_Union[SocketOfferChange, _Mapping]] = ...) -> None: ...

class SocketOfferChange(_message.Message):
    __slots__ = ("kinds", "extensions")
    KINDS_FIELD_NUMBER: _ClassVar[int]
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    kinds: SocketKindList
    extensions: SocketExtensionList
    def __init__(self, kinds: _Optional[_Union[SocketKindList, _Mapping]] = ..., extensions: _Optional[_Union[SocketExtensionList, _Mapping]] = ...) -> None: ...

class SocketKindList(_message.Message):
    __slots__ = ("kinds",)
    KINDS_FIELD_NUMBER: _ClassVar[int]
    kinds: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, kinds: _Optional[_Iterable[str]] = ...) -> None: ...

class SocketExtensionList(_message.Message):
    __slots__ = ("extensions",)
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    extensions: _containers.RepeatedCompositeFieldContainer[_stream_pb2.NodeOffer.Extension]
    def __init__(self, extensions: _Optional[_Iterable[_Union[_stream_pb2.NodeOffer.Extension, _Mapping]]] = ...) -> None: ...

class SocketUpdateBody(_message.Message):
    __slots__ = ("kinds", "extensions", "sent")
    KINDS_FIELD_NUMBER: _ClassVar[int]
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    SENT_FIELD_NUMBER: _ClassVar[int]
    kinds: _containers.RepeatedScalarFieldContainer[str]
    extensions: _containers.RepeatedCompositeFieldContainer[_stream_pb2.NodeOffer.Extension]
    sent: bool
    def __init__(self, kinds: _Optional[_Iterable[str]] = ..., extensions: _Optional[_Iterable[_Union[_stream_pb2.NodeOffer.Extension, _Mapping]]] = ..., sent: _Optional[bool] = ...) -> None: ...
