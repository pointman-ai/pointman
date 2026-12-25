import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import events_pb2 as _events_pb2
from pointman.v1 import jobs_pb2 as _jobs_pb2
from pointman.v1 import node_settings_pb2 as _node_settings_pb2
from pointman.v1 import panes_pb2 as _panes_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from pointman.v1 import terminals_pb2 as _terminals_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Frame(_message.Message):
    __slots__ = ("node_hello", "app_hello", "node_welcome", "app_welcome", "call", "reply", "command", "cancel", "update", "error", "config", "themes", "event", "gap", "term", "term_ctl", "pane", "pane_ctl", "panes_held", "call_relay", "traces_held", "vault", "notes", "syncs", "job_ended", "draft", "drafts_held")
    NODE_HELLO_FIELD_NUMBER: _ClassVar[int]
    APP_HELLO_FIELD_NUMBER: _ClassVar[int]
    NODE_WELCOME_FIELD_NUMBER: _ClassVar[int]
    APP_WELCOME_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    REPLY_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    CANCEL_FIELD_NUMBER: _ClassVar[int]
    UPDATE_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    CONFIG_FIELD_NUMBER: _ClassVar[int]
    THEMES_FIELD_NUMBER: _ClassVar[int]
    EVENT_FIELD_NUMBER: _ClassVar[int]
    GAP_FIELD_NUMBER: _ClassVar[int]
    TERM_FIELD_NUMBER: _ClassVar[int]
    TERM_CTL_FIELD_NUMBER: _ClassVar[int]
    PANE_FIELD_NUMBER: _ClassVar[int]
    PANE_CTL_FIELD_NUMBER: _ClassVar[int]
    PANES_HELD_FIELD_NUMBER: _ClassVar[int]
    CALL_RELAY_FIELD_NUMBER: _ClassVar[int]
    TRACES_HELD_FIELD_NUMBER: _ClassVar[int]
    VAULT_FIELD_NUMBER: _ClassVar[int]
    NOTES_FIELD_NUMBER: _ClassVar[int]
    SYNCS_FIELD_NUMBER: _ClassVar[int]
    JOB_ENDED_FIELD_NUMBER: _ClassVar[int]
    DRAFT_FIELD_NUMBER: _ClassVar[int]
    DRAFTS_HELD_FIELD_NUMBER: _ClassVar[int]
    node_hello: NodeHelloFrame
    app_hello: AppHelloFrame
    node_welcome: NodeWelcomeFrame
    app_welcome: AppWelcomeFrame
    call: CallFrame
    reply: ReplyFrame
    command: CommandFrame
    cancel: CancelFrame
    update: UpdateFrame
    error: ErrorFrame
    config: ConfigFrame
    themes: ThemesFrame
    event: EventFrame
    gap: GapFrame
    term: TermFrame
    term_ctl: TermCtlFrame
    pane: PaneFrame
    pane_ctl: PaneCtlFrame
    panes_held: PanesHeldFrame
    call_relay: CallRelayFrame
    traces_held: TracesHeldFrame
    vault: VaultFrame
    notes: NotesFrame
    syncs: SyncsFrame
    job_ended: JobEndedFrame
    draft: DraftFrame
    drafts_held: DraftsHeldFrame
    def __init__(self, node_hello: _Optional[_Union[NodeHelloFrame, _Mapping]] = ..., app_hello: _Optional[_Union[AppHelloFrame, _Mapping]] = ..., node_welcome: _Optional[_Union[NodeWelcomeFrame, _Mapping]] = ..., app_welcome: _Optional[_Union[AppWelcomeFrame, _Mapping]] = ..., call: _Optional[_Union[CallFrame, _Mapping]] = ..., reply: _Optional[_Union[ReplyFrame, _Mapping]] = ..., command: _Optional[_Union[CommandFrame, _Mapping]] = ..., cancel: _Optional[_Union[CancelFrame, _Mapping]] = ..., update: _Optional[_Union[UpdateFrame, _Mapping]] = ..., error: _Optional[_Union[ErrorFrame, _Mapping]] = ..., config: _Optional[_Union[ConfigFrame, _Mapping]] = ..., themes: _Optional[_Union[ThemesFrame, _Mapping]] = ..., event: _Optional[_Union[EventFrame, _Mapping]] = ..., gap: _Optional[_Union[GapFrame, _Mapping]] = ..., term: _Optional[_Union[TermFrame, _Mapping]] = ..., term_ctl: _Optional[_Union[TermCtlFrame, _Mapping]] = ..., pane: _Optional[_Union[PaneFrame, _Mapping]] = ..., pane_ctl: _Optional[_Union[PaneCtlFrame, _Mapping]] = ..., panes_held: _Optional[_Union[PanesHeldFrame, _Mapping]] = ..., call_relay: _Optional[_Union[CallRelayFrame, _Mapping]] = ..., traces_held: _Optional[_Union[TracesHeldFrame, _Mapping]] = ..., vault: _Optional[_Union[VaultFrame, _Mapping]] = ..., notes: _Optional[_Union[NotesFrame, _Mapping]] = ..., syncs: _Optional[_Union[SyncsFrame, _Mapping]] = ..., job_ended: _Optional[_Union[JobEndedFrame, _Mapping]] = ..., draft: _Optional[_Union[DraftFrame, _Mapping]] = ..., drafts_held: _Optional[_Union[DraftsHeldFrame, _Mapping]] = ...) -> None: ...

class NodeOffer(_message.Message):
    __slots__ = ("kinds", "extensions", "harnesses", "settings", "settings_version", "awake")
    class Extension(_message.Message):
        __slots__ = ("id", "version", "state", "today")
        ID_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        TODAY_FIELD_NUMBER: _ClassVar[int]
        id: str
        version: str
        state: str
        today: _containers.RepeatedCompositeFieldContainer[NodeOffer.Section]
        def __init__(self, id: _Optional[str] = ..., version: _Optional[str] = ..., state: _Optional[str] = ..., today: _Optional[_Iterable[_Union[NodeOffer.Section, _Mapping]]] = ...) -> None: ...
    class Section(_message.Message):
        __slots__ = ("id", "title", "pane", "target")
        ID_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        PANE_FIELD_NUMBER: _ClassVar[int]
        TARGET_FIELD_NUMBER: _ClassVar[int]
        id: str
        title: str
        pane: str
        target: _struct_pb2.Struct
        def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., pane: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    class Harness(_message.Message):
        __slots__ = ("id", "version", "how")
        ID_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        HOW_FIELD_NUMBER: _ClassVar[int]
        id: str
        version: str
        how: str
        def __init__(self, id: _Optional[str] = ..., version: _Optional[str] = ..., how: _Optional[str] = ...) -> None: ...
    KINDS_FIELD_NUMBER: _ClassVar[int]
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    HARNESSES_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_VERSION_FIELD_NUMBER: _ClassVar[int]
    AWAKE_FIELD_NUMBER: _ClassVar[int]
    kinds: _containers.RepeatedScalarFieldContainer[str]
    extensions: _containers.RepeatedCompositeFieldContainer[NodeOffer.Extension]
    harnesses: _containers.RepeatedCompositeFieldContainer[NodeOffer.Harness]
    settings: _node_settings_pb2.NodeSettings
    settings_version: str
    awake: _node_settings_pb2.KeepAwakeStatus
    def __init__(self, kinds: _Optional[_Iterable[str]] = ..., extensions: _Optional[_Iterable[_Union[NodeOffer.Extension, _Mapping]]] = ..., harnesses: _Optional[_Iterable[_Union[NodeOffer.Harness, _Mapping]]] = ..., settings: _Optional[_Union[_node_settings_pb2.NodeSettings, _Mapping]] = ..., settings_version: _Optional[str] = ..., awake: _Optional[_Union[_node_settings_pb2.KeepAwakeStatus, _Mapping]] = ...) -> None: ...

class NodeHelloFrame(_message.Message):
    __slots__ = ("protocol", "node", "machine", "version", "offer", "calls", "run_steps")
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    OFFER_FIELD_NUMBER: _ClassVar[int]
    CALLS_FIELD_NUMBER: _ClassVar[int]
    RUN_STEPS_FIELD_NUMBER: _ClassVar[int]
    protocol: int
    node: str
    machine: _refs_pb2.MachineRef
    version: str
    offer: NodeOffer
    calls: _containers.RepeatedCompositeFieldContainer[_refs_pb2.CallRef]
    run_steps: _containers.RepeatedCompositeFieldContainer[_refs_pb2.JobRef]
    def __init__(self, protocol: _Optional[int] = ..., node: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., version: _Optional[str] = ..., offer: _Optional[_Union[NodeOffer, _Mapping]] = ..., calls: _Optional[_Iterable[_Union[_refs_pb2.CallRef, _Mapping]]] = ..., run_steps: _Optional[_Iterable[_Union[_refs_pb2.JobRef, _Mapping]]] = ...) -> None: ...

class AppHelloFrame(_message.Message):
    __slots__ = ("protocol", "app", "version", "after")
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    protocol: int
    app: str
    version: str
    after: _refs_pb2.EventRef
    def __init__(self, protocol: _Optional[int] = ..., app: _Optional[str] = ..., version: _Optional[str] = ..., after: _Optional[_Union[_refs_pb2.EventRef, _Mapping]] = ...) -> None: ...

class NodeWelcomeFrame(_message.Message):
    __slots__ = ("protocol", "core", "node", "ping", "pane_resume", "term_resume", "machine")
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    CORE_FIELD_NUMBER: _ClassVar[int]
    NODE_FIELD_NUMBER: _ClassVar[int]
    PING_FIELD_NUMBER: _ClassVar[int]
    PANE_RESUME_FIELD_NUMBER: _ClassVar[int]
    TERM_RESUME_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    protocol: int
    core: str
    node: str
    ping: _duration_pb2.Duration
    pane_resume: _duration_pb2.Duration
    term_resume: _duration_pb2.Duration
    machine: _refs_pb2.MachineRef
    def __init__(self, protocol: _Optional[int] = ..., core: _Optional[str] = ..., node: _Optional[str] = ..., ping: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., pane_resume: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., term_resume: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class AppWelcomeFrame(_message.Message):
    __slots__ = ("protocol", "core", "app", "cursor", "ping", "keeps_shells")
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    CORE_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    PING_FIELD_NUMBER: _ClassVar[int]
    KEEPS_SHELLS_FIELD_NUMBER: _ClassVar[int]
    protocol: int
    core: str
    app: str
    cursor: _refs_pb2.EventRef
    ping: _duration_pb2.Duration
    keeps_shells: bool
    def __init__(self, protocol: _Optional[int] = ..., core: _Optional[str] = ..., app: _Optional[str] = ..., cursor: _Optional[_Union[_refs_pb2.EventRef, _Mapping]] = ..., ping: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., keeps_shells: _Optional[bool] = ...) -> None: ...

class CallFrame(_message.Message):
    __slots__ = ("id", "method", "path", "query", "headers", "body")
    class HeadersEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    METHOD_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    HEADERS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    id: int
    method: str
    path: str
    query: _struct_pb2.Struct
    headers: _containers.ScalarMap[str, str]
    body: str
    def __init__(self, id: _Optional[int] = ..., method: _Optional[str] = ..., path: _Optional[str] = ..., query: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., headers: _Optional[_Mapping[str, str]] = ..., body: _Optional[str] = ...) -> None: ...

class ReplyFrame(_message.Message):
    __slots__ = ("id", "status", "body")
    ID_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    id: int
    status: int
    body: str
    def __init__(self, id: _Optional[int] = ..., status: _Optional[int] = ..., body: _Optional[str] = ...) -> None: ...

class CommandFrame(_message.Message):
    __slots__ = ("id", "kind", "params", "machine", "created_at", "created_by")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARAMS_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    CREATED_BY_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: str
    params: _jobs_pb2.JobParams
    machine: _refs_pb2.MachineRef
    created_at: _timestamp_pb2.Timestamp
    created_by: _refs_pb2.MemberRef
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., params: _Optional[_Union[_jobs_pb2.JobParams, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., created_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class CancelFrame(_message.Message):
    __slots__ = ("job",)
    JOB_FIELD_NUMBER: _ClassVar[int]
    job: _refs_pb2.JobRef
    def __init__(self, job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ...) -> None: ...

class UpdateFrame(_message.Message):
    __slots__ = ("offer",)
    OFFER_FIELD_NUMBER: _ClassVar[int]
    offer: NodeOffer
    def __init__(self, offer: _Optional[_Union[NodeOffer, _Mapping]] = ...) -> None: ...

class ErrorFrame(_message.Message):
    __slots__ = ("message",)
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    message: str
    def __init__(self, message: _Optional[str] = ...) -> None: ...

class ConfigFrame(_message.Message):
    __slots__ = ("version",)
    VERSION_FIELD_NUMBER: _ClassVar[int]
    version: int
    def __init__(self, version: _Optional[int] = ...) -> None: ...

class ThemesFrame(_message.Message):
    __slots__ = ("version",)
    VERSION_FIELD_NUMBER: _ClassVar[int]
    version: int
    def __init__(self, version: _Optional[int] = ...) -> None: ...

class VaultFrame(_message.Message):
    __slots__ = ("version",)
    VERSION_FIELD_NUMBER: _ClassVar[int]
    version: int
    def __init__(self, version: _Optional[int] = ...) -> None: ...

class NotesFrame(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class SyncsFrame(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class JobEndedFrame(_message.Message):
    __slots__ = ("job", "kind", "state", "message", "result")
    JOB_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    job: _refs_pb2.JobRef
    kind: str
    state: _jobs_pb2.Job.State
    message: str
    result: _jobs_pb2.JobResult
    def __init__(self, job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., kind: _Optional[str] = ..., state: _Optional[_Union[_jobs_pb2.Job.State, str]] = ..., message: _Optional[str] = ..., result: _Optional[_Union[_jobs_pb2.JobResult, _Mapping]] = ...) -> None: ...

class EventFrame(_message.Message):
    __slots__ = ("event", "linked")
    EVENT_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    event: _events_pb2.Event
    linked: _common_pb2.Linked
    def __init__(self, event: _Optional[_Union[_events_pb2.Event, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GapFrame(_message.Message):
    __slots__ = ("cursor",)
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    cursor: _refs_pb2.EventRef
    def __init__(self, cursor: _Optional[_Union[_refs_pb2.EventRef, _Mapping]] = ...) -> None: ...

class TermFrame(_message.Message):
    __slots__ = ("terminal", "seq", "data")
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    terminal: _refs_pb2.TerminalRef
    seq: int
    data: bytes
    def __init__(self, terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ..., seq: _Optional[int] = ..., data: _Optional[bytes] = ...) -> None: ...

class DirectPath(_message.Message):
    __slots__ = ("port", "addrs", "iroh", "relay")
    PORT_FIELD_NUMBER: _ClassVar[int]
    ADDRS_FIELD_NUMBER: _ClassVar[int]
    IROH_FIELD_NUMBER: _ClassVar[int]
    RELAY_FIELD_NUMBER: _ClassVar[int]
    port: int
    addrs: _containers.RepeatedScalarFieldContainer[str]
    iroh: str
    relay: str
    def __init__(self, port: _Optional[int] = ..., addrs: _Optional[_Iterable[str]] = ..., iroh: _Optional[str] = ..., relay: _Optional[str] = ...) -> None: ...

class TermCtlFrame(_message.Message):
    __slots__ = ("terminal", "resize", "keys", "close", "reattach", "opened", "closed", "direct", "driver", "resumed", "resume", "away")
    class Resize(_message.Message):
        __slots__ = ("cols", "rows")
        COLS_FIELD_NUMBER: _ClassVar[int]
        ROWS_FIELD_NUMBER: _ClassVar[int]
        cols: int
        rows: int
        def __init__(self, cols: _Optional[int] = ..., rows: _Optional[int] = ...) -> None: ...
    class Keys(_message.Message):
        __slots__ = ("on",)
        ON_FIELD_NUMBER: _ClassVar[int]
        on: bool
        def __init__(self, on: _Optional[bool] = ...) -> None: ...
    class Close(_message.Message):
        __slots__ = ("reason",)
        REASON_FIELD_NUMBER: _ClassVar[int]
        reason: str
        def __init__(self, reason: _Optional[str] = ...) -> None: ...
    class Reattach(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Opened(_message.Message):
        __slots__ = ("cols", "rows", "direct")
        COLS_FIELD_NUMBER: _ClassVar[int]
        ROWS_FIELD_NUMBER: _ClassVar[int]
        DIRECT_FIELD_NUMBER: _ClassVar[int]
        cols: int
        rows: int
        direct: DirectPath
        def __init__(self, cols: _Optional[int] = ..., rows: _Optional[int] = ..., direct: _Optional[_Union[DirectPath, _Mapping]] = ...) -> None: ...
    class Closed(_message.Message):
        __slots__ = ("reason", "bytes_up", "bytes_down")
        REASON_FIELD_NUMBER: _ClassVar[int]
        BYTES_UP_FIELD_NUMBER: _ClassVar[int]
        BYTES_DOWN_FIELD_NUMBER: _ClassVar[int]
        reason: str
        bytes_up: int
        bytes_down: int
        def __init__(self, reason: _Optional[str] = ..., bytes_up: _Optional[int] = ..., bytes_down: _Optional[int] = ...) -> None: ...
    class Direct(_message.Message):
        __slots__ = ("on", "direct")
        ON_FIELD_NUMBER: _ClassVar[int]
        DIRECT_FIELD_NUMBER: _ClassVar[int]
        on: bool
        direct: DirectPath
        def __init__(self, on: _Optional[bool] = ..., direct: _Optional[_Union[DirectPath, _Mapping]] = ...) -> None: ...
    class Driver(_message.Message):
        __slots__ = ("agent", "until", "mode")
        AGENT_FIELD_NUMBER: _ClassVar[int]
        UNTIL_FIELD_NUMBER: _ClassVar[int]
        MODE_FIELD_NUMBER: _ClassVar[int]
        agent: _refs_pb2.MemberRef
        until: _timestamp_pb2.Timestamp
        mode: _terminals_pb2.Terminal.DriverMode
        def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., mode: _Optional[_Union[_terminals_pb2.Terminal.DriverMode, str]] = ...) -> None: ...
    class Resumed(_message.Message):
        __slots__ = ("epoch", "screen")
        EPOCH_FIELD_NUMBER: _ClassVar[int]
        SCREEN_FIELD_NUMBER: _ClassVar[int]
        epoch: int
        screen: bool
        def __init__(self, epoch: _Optional[int] = ..., screen: _Optional[bool] = ...) -> None: ...
    class Resume(_message.Message):
        __slots__ = ("terminals",)
        class Claim(_message.Message):
            __slots__ = ("terminal", "epoch")
            TERMINAL_FIELD_NUMBER: _ClassVar[int]
            EPOCH_FIELD_NUMBER: _ClassVar[int]
            terminal: _refs_pb2.TerminalRef
            epoch: int
            def __init__(self, terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ..., epoch: _Optional[int] = ...) -> None: ...
        TERMINALS_FIELD_NUMBER: _ClassVar[int]
        terminals: _containers.RepeatedCompositeFieldContainer[TermCtlFrame.Resume.Claim]
        def __init__(self, terminals: _Optional[_Iterable[_Union[TermCtlFrame.Resume.Claim, _Mapping]]] = ...) -> None: ...
    class Away(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    TERMINAL_FIELD_NUMBER: _ClassVar[int]
    RESIZE_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    CLOSE_FIELD_NUMBER: _ClassVar[int]
    REATTACH_FIELD_NUMBER: _ClassVar[int]
    OPENED_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    DIRECT_FIELD_NUMBER: _ClassVar[int]
    DRIVER_FIELD_NUMBER: _ClassVar[int]
    RESUMED_FIELD_NUMBER: _ClassVar[int]
    RESUME_FIELD_NUMBER: _ClassVar[int]
    AWAY_FIELD_NUMBER: _ClassVar[int]
    terminal: _refs_pb2.TerminalRef
    resize: TermCtlFrame.Resize
    keys: TermCtlFrame.Keys
    close: TermCtlFrame.Close
    reattach: TermCtlFrame.Reattach
    opened: TermCtlFrame.Opened
    closed: TermCtlFrame.Closed
    direct: TermCtlFrame.Direct
    driver: TermCtlFrame.Driver
    resumed: TermCtlFrame.Resumed
    resume: TermCtlFrame.Resume
    away: TermCtlFrame.Away
    def __init__(self, terminal: _Optional[_Union[_refs_pb2.TerminalRef, _Mapping]] = ..., resize: _Optional[_Union[TermCtlFrame.Resize, _Mapping]] = ..., keys: _Optional[_Union[TermCtlFrame.Keys, _Mapping]] = ..., close: _Optional[_Union[TermCtlFrame.Close, _Mapping]] = ..., reattach: _Optional[_Union[TermCtlFrame.Reattach, _Mapping]] = ..., opened: _Optional[_Union[TermCtlFrame.Opened, _Mapping]] = ..., closed: _Optional[_Union[TermCtlFrame.Closed, _Mapping]] = ..., direct: _Optional[_Union[TermCtlFrame.Direct, _Mapping]] = ..., driver: _Optional[_Union[TermCtlFrame.Driver, _Mapping]] = ..., resumed: _Optional[_Union[TermCtlFrame.Resumed, _Mapping]] = ..., resume: _Optional[_Union[TermCtlFrame.Resume, _Mapping]] = ..., away: _Optional[_Union[TermCtlFrame.Away, _Mapping]] = ...) -> None: ...

class PaneFrame(_message.Message):
    __slots__ = ("pane", "seq", "set", "input", "refused", "file", "edit", "message")
    class Message(_message.Message):
        __slots__ = ("data",)
        DATA_FIELD_NUMBER: _ClassVar[int]
        data: _struct_pb2.Value
        def __init__(self, data: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ...) -> None: ...
    class Edit(_message.Message):
        __slots__ = ("edits",)
        EDITS_FIELD_NUMBER: _ClassVar[int]
        edits: _containers.RepeatedCompositeFieldContainer[_panes_pb2.PaneEdit]
        def __init__(self, edits: _Optional[_Iterable[_Union[_panes_pb2.PaneEdit, _Mapping]]] = ...) -> None: ...
    class Refused(_message.Message):
        __slots__ = ("input", "reason")
        INPUT_FIELD_NUMBER: _ClassVar[int]
        REASON_FIELD_NUMBER: _ClassVar[int]
        input: int
        reason: str
        def __init__(self, input: _Optional[int] = ..., reason: _Optional[str] = ...) -> None: ...
    class File(_message.Message):
        __slots__ = ("req", "path", "status", "content_type", "data", "part", "more")
        REQ_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        STATUS_FIELD_NUMBER: _ClassVar[int]
        CONTENT_TYPE_FIELD_NUMBER: _ClassVar[int]
        DATA_FIELD_NUMBER: _ClassVar[int]
        PART_FIELD_NUMBER: _ClassVar[int]
        MORE_FIELD_NUMBER: _ClassVar[int]
        req: int
        path: str
        status: int
        content_type: str
        data: bytes
        part: int
        more: bool
        def __init__(self, req: _Optional[int] = ..., path: _Optional[str] = ..., status: _Optional[int] = ..., content_type: _Optional[str] = ..., data: _Optional[bytes] = ..., part: _Optional[int] = ..., more: _Optional[bool] = ...) -> None: ...
    PANE_FIELD_NUMBER: _ClassVar[int]
    SEQ_FIELD_NUMBER: _ClassVar[int]
    SET_FIELD_NUMBER: _ClassVar[int]
    INPUT_FIELD_NUMBER: _ClassVar[int]
    REFUSED_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    EDIT_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    seq: int
    set: _panes_pb2.PaneContent
    input: _panes_pb2.PaneInput
    refused: PaneFrame.Refused
    file: PaneFrame.File
    edit: PaneFrame.Edit
    message: PaneFrame.Message
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., seq: _Optional[int] = ..., set: _Optional[_Union[_panes_pb2.PaneContent, _Mapping]] = ..., input: _Optional[_Union[_panes_pb2.PaneInput, _Mapping]] = ..., refused: _Optional[_Union[PaneFrame.Refused, _Mapping]] = ..., file: _Optional[_Union[PaneFrame.File, _Mapping]] = ..., edit: _Optional[_Union[PaneFrame.Edit, _Mapping]] = ..., message: _Optional[_Union[PaneFrame.Message, _Mapping]] = ...) -> None: ...

class PaneCtlFrame(_message.Message):
    __slots__ = ("pane", "opened", "title", "context", "resend", "get", "close", "closed", "direct", "controlled", "control", "resume")
    class Opened(_message.Message):
        __slots__ = ("format", "title", "path", "video", "call", "direct", "control")
        class Video(_message.Message):
            __slots__ = ("codec", "width", "height", "fps", "audio")
            CODEC_FIELD_NUMBER: _ClassVar[int]
            WIDTH_FIELD_NUMBER: _ClassVar[int]
            HEIGHT_FIELD_NUMBER: _ClassVar[int]
            FPS_FIELD_NUMBER: _ClassVar[int]
            AUDIO_FIELD_NUMBER: _ClassVar[int]
            codec: str
            width: int
            height: int
            fps: float
            audio: PaneCtlFrame.Opened.Audio
            def __init__(self, codec: _Optional[str] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., fps: _Optional[float] = ..., audio: _Optional[_Union[PaneCtlFrame.Opened.Audio, _Mapping]] = ...) -> None: ...
        class Call(_message.Message):
            __slots__ = ("down", "up")
            DOWN_FIELD_NUMBER: _ClassVar[int]
            UP_FIELD_NUMBER: _ClassVar[int]
            down: PaneCtlFrame.Opened.Audio
            up: PaneCtlFrame.Opened.Audio
            def __init__(self, down: _Optional[_Union[PaneCtlFrame.Opened.Audio, _Mapping]] = ..., up: _Optional[_Union[PaneCtlFrame.Opened.Audio, _Mapping]] = ...) -> None: ...
        class Audio(_message.Message):
            __slots__ = ("codec", "rate", "channels")
            CODEC_FIELD_NUMBER: _ClassVar[int]
            RATE_FIELD_NUMBER: _ClassVar[int]
            CHANNELS_FIELD_NUMBER: _ClassVar[int]
            codec: str
            rate: int
            channels: int
            def __init__(self, codec: _Optional[str] = ..., rate: _Optional[int] = ..., channels: _Optional[int] = ...) -> None: ...
        FORMAT_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        VIDEO_FIELD_NUMBER: _ClassVar[int]
        CALL_FIELD_NUMBER: _ClassVar[int]
        DIRECT_FIELD_NUMBER: _ClassVar[int]
        CONTROL_FIELD_NUMBER: _ClassVar[int]
        format: _panes_pb2.PaneFormat
        title: str
        path: str
        video: PaneCtlFrame.Opened.Video
        call: PaneCtlFrame.Opened.Call
        direct: DirectPath
        control: bool
        def __init__(self, format: _Optional[_Union[_panes_pb2.PaneFormat, str]] = ..., title: _Optional[str] = ..., path: _Optional[str] = ..., video: _Optional[_Union[PaneCtlFrame.Opened.Video, _Mapping]] = ..., call: _Optional[_Union[PaneCtlFrame.Opened.Call, _Mapping]] = ..., direct: _Optional[_Union[DirectPath, _Mapping]] = ..., control: _Optional[bool] = ...) -> None: ...
    class Title(_message.Message):
        __slots__ = ("title",)
        TITLE_FIELD_NUMBER: _ClassVar[int]
        title: str
        def __init__(self, title: _Optional[str] = ...) -> None: ...
    class Context(_message.Message):
        __slots__ = ("context",)
        CONTEXT_FIELD_NUMBER: _ClassVar[int]
        context: _panes_pb2.PaneContext
        def __init__(self, context: _Optional[_Union[_panes_pb2.PaneContext, _Mapping]] = ...) -> None: ...
    class Resend(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Get(_message.Message):
        __slots__ = ("path", "req")
        PATH_FIELD_NUMBER: _ClassVar[int]
        REQ_FIELD_NUMBER: _ClassVar[int]
        path: str
        req: int
        def __init__(self, path: _Optional[str] = ..., req: _Optional[int] = ...) -> None: ...
    class Close(_message.Message):
        __slots__ = ("reason",)
        REASON_FIELD_NUMBER: _ClassVar[int]
        reason: str
        def __init__(self, reason: _Optional[str] = ...) -> None: ...
    class Closed(_message.Message):
        __slots__ = ("reason", "bytes_down", "bytes_up", "as_of")
        REASON_FIELD_NUMBER: _ClassVar[int]
        BYTES_DOWN_FIELD_NUMBER: _ClassVar[int]
        BYTES_UP_FIELD_NUMBER: _ClassVar[int]
        AS_OF_FIELD_NUMBER: _ClassVar[int]
        reason: str
        bytes_down: int
        bytes_up: int
        as_of: _timestamp_pb2.Timestamp
        def __init__(self, reason: _Optional[str] = ..., bytes_down: _Optional[int] = ..., bytes_up: _Optional[int] = ..., as_of: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    class Direct(_message.Message):
        __slots__ = ("on", "direct")
        ON_FIELD_NUMBER: _ClassVar[int]
        DIRECT_FIELD_NUMBER: _ClassVar[int]
        on: bool
        direct: DirectPath
        def __init__(self, on: _Optional[bool] = ..., direct: _Optional[_Union[DirectPath, _Mapping]] = ...) -> None: ...
    class Controlled(_message.Message):
        __slots__ = ("until", "by", "reason")
        class Controller(_message.Message):
            __slots__ = ("person", "device")
            PERSON_FIELD_NUMBER: _ClassVar[int]
            DEVICE_FIELD_NUMBER: _ClassVar[int]
            person: _refs_pb2.MemberRef
            device: _refs_pb2.DeviceRef
            def __init__(self, person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[_Union[_refs_pb2.DeviceRef, _Mapping]] = ...) -> None: ...
        UNTIL_FIELD_NUMBER: _ClassVar[int]
        BY_FIELD_NUMBER: _ClassVar[int]
        REASON_FIELD_NUMBER: _ClassVar[int]
        until: _timestamp_pb2.Timestamp
        by: PaneCtlFrame.Controlled.Controller
        reason: str
        def __init__(self, until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., by: _Optional[_Union[PaneCtlFrame.Controlled.Controller, _Mapping]] = ..., reason: _Optional[str] = ...) -> None: ...
    class Control(_message.Message):
        __slots__ = ("signed",)
        SIGNED_FIELD_NUMBER: _ClassVar[int]
        signed: _signed_pb2.Signed
        def __init__(self, signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...
    class Resume(_message.Message):
        __slots__ = ("panes",)
        class Claim(_message.Message):
            __slots__ = ("pane", "extension", "open", "target", "person", "up", "call")
            PANE_FIELD_NUMBER: _ClassVar[int]
            EXTENSION_FIELD_NUMBER: _ClassVar[int]
            OPEN_FIELD_NUMBER: _ClassVar[int]
            TARGET_FIELD_NUMBER: _ClassVar[int]
            PERSON_FIELD_NUMBER: _ClassVar[int]
            UP_FIELD_NUMBER: _ClassVar[int]
            CALL_FIELD_NUMBER: _ClassVar[int]
            pane: _refs_pb2.PaneRef
            extension: _refs_pb2.ExtensionRef
            open: str
            target: _struct_pb2.Struct
            person: _refs_pb2.MemberRef
            up: int
            call: _refs_pb2.CallRef
            def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., up: _Optional[int] = ..., call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ...) -> None: ...
        PANES_FIELD_NUMBER: _ClassVar[int]
        panes: _containers.RepeatedCompositeFieldContainer[PaneCtlFrame.Resume.Claim]
        def __init__(self, panes: _Optional[_Iterable[_Union[PaneCtlFrame.Resume.Claim, _Mapping]]] = ...) -> None: ...
    PANE_FIELD_NUMBER: _ClassVar[int]
    OPENED_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_FIELD_NUMBER: _ClassVar[int]
    RESEND_FIELD_NUMBER: _ClassVar[int]
    GET_FIELD_NUMBER: _ClassVar[int]
    CLOSE_FIELD_NUMBER: _ClassVar[int]
    CLOSED_FIELD_NUMBER: _ClassVar[int]
    DIRECT_FIELD_NUMBER: _ClassVar[int]
    CONTROLLED_FIELD_NUMBER: _ClassVar[int]
    CONTROL_FIELD_NUMBER: _ClassVar[int]
    RESUME_FIELD_NUMBER: _ClassVar[int]
    pane: _refs_pb2.PaneRef
    opened: PaneCtlFrame.Opened
    title: PaneCtlFrame.Title
    context: PaneCtlFrame.Context
    resend: PaneCtlFrame.Resend
    get: PaneCtlFrame.Get
    close: PaneCtlFrame.Close
    closed: PaneCtlFrame.Closed
    direct: PaneCtlFrame.Direct
    controlled: PaneCtlFrame.Controlled
    control: PaneCtlFrame.Control
    resume: PaneCtlFrame.Resume
    def __init__(self, pane: _Optional[_Union[_refs_pb2.PaneRef, _Mapping]] = ..., opened: _Optional[_Union[PaneCtlFrame.Opened, _Mapping]] = ..., title: _Optional[_Union[PaneCtlFrame.Title, _Mapping]] = ..., context: _Optional[_Union[PaneCtlFrame.Context, _Mapping]] = ..., resend: _Optional[_Union[PaneCtlFrame.Resend, _Mapping]] = ..., get: _Optional[_Union[PaneCtlFrame.Get, _Mapping]] = ..., close: _Optional[_Union[PaneCtlFrame.Close, _Mapping]] = ..., closed: _Optional[_Union[PaneCtlFrame.Closed, _Mapping]] = ..., direct: _Optional[_Union[PaneCtlFrame.Direct, _Mapping]] = ..., controlled: _Optional[_Union[PaneCtlFrame.Controlled, _Mapping]] = ..., control: _Optional[_Union[PaneCtlFrame.Control, _Mapping]] = ..., resume: _Optional[_Union[PaneCtlFrame.Resume, _Mapping]] = ...) -> None: ...

class PanesHeldFrame(_message.Message):
    __slots__ = ("ids",)
    IDS_FIELD_NUMBER: _ClassVar[int]
    ids: _containers.RepeatedCompositeFieldContainer[_refs_pb2.PaneRef]
    def __init__(self, ids: _Optional[_Iterable[_Union[_refs_pb2.PaneRef, _Mapping]]] = ...) -> None: ...

class TracesHeldFrame(_message.Message):
    __slots__ = ("runs", "channels")
    RUNS_FIELD_NUMBER: _ClassVar[int]
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    runs: _containers.RepeatedCompositeFieldContainer[_refs_pb2.RunRef]
    channels: _containers.RepeatedCompositeFieldContainer[_refs_pb2.ChannelRef]
    def __init__(self, runs: _Optional[_Iterable[_Union[_refs_pb2.RunRef, _Mapping]]] = ..., channels: _Optional[_Iterable[_Union[_refs_pb2.ChannelRef, _Mapping]]] = ...) -> None: ...

class CallRelayFrame(_message.Message):
    __slots__ = ("call", "agent", "n", "join", "joined", "say", "interrupt", "leave", "text", "tool", "turn", "left", "hello", "ack", "look", "looked")
    class Join(_message.Message):
        __slots__ = ("instructions", "effort", "direct", "secret")
        INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
        EFFORT_FIELD_NUMBER: _ClassVar[int]
        DIRECT_FIELD_NUMBER: _ClassVar[int]
        SECRET_FIELD_NUMBER: _ClassVar[int]
        instructions: str
        effort: str
        direct: DirectPath
        secret: bytes
        def __init__(self, instructions: _Optional[str] = ..., effort: _Optional[str] = ..., direct: _Optional[_Union[DirectPath, _Mapping]] = ..., secret: _Optional[bytes] = ...) -> None: ...
    class Hello(_message.Message):
        __slots__ = ("secret",)
        SECRET_FIELD_NUMBER: _ClassVar[int]
        secret: bytes
        def __init__(self, secret: _Optional[bytes] = ...) -> None: ...
    class Ack(_message.Message):
        __slots__ = ("n",)
        N_FIELD_NUMBER: _ClassVar[int]
        n: int
        def __init__(self, n: _Optional[int] = ...) -> None: ...
    class Joined(_message.Message):
        __slots__ = ("live", "voice", "voice_speed")
        LIVE_FIELD_NUMBER: _ClassVar[int]
        VOICE_FIELD_NUMBER: _ClassVar[int]
        VOICE_SPEED_FIELD_NUMBER: _ClassVar[int]
        live: _refs_pb2.RunRef
        voice: str
        voice_speed: float
        def __init__(self, live: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., voice: _Optional[str] = ..., voice_speed: _Optional[float] = ...) -> None: ...
    class Say(_message.Message):
        __slots__ = ("text", "shown")
        TEXT_FIELD_NUMBER: _ClassVar[int]
        SHOWN_FIELD_NUMBER: _ClassVar[int]
        text: str
        shown: _containers.RepeatedCompositeFieldContainer[CallRelayFrame.Shown]
        def __init__(self, text: _Optional[str] = ..., shown: _Optional[_Iterable[_Union[CallRelayFrame.Shown, _Mapping]]] = ...) -> None: ...
    class Shown(_message.Message):
        __slots__ = ("caption", "jpeg")
        CAPTION_FIELD_NUMBER: _ClassVar[int]
        JPEG_FIELD_NUMBER: _ClassVar[int]
        caption: str
        jpeg: bytes
        def __init__(self, caption: _Optional[str] = ..., jpeg: _Optional[bytes] = ...) -> None: ...
    class Look(_message.Message):
        __slots__ = ("id", "share", "region")
        ID_FIELD_NUMBER: _ClassVar[int]
        SHARE_FIELD_NUMBER: _ClassVar[int]
        REGION_FIELD_NUMBER: _ClassVar[int]
        id: int
        share: _refs_pb2.CallShareRef
        region: CallRelayFrame.Region
        def __init__(self, id: _Optional[int] = ..., share: _Optional[_Union[_refs_pb2.CallShareRef, _Mapping]] = ..., region: _Optional[_Union[CallRelayFrame.Region, _Mapping]] = ...) -> None: ...
    class Region(_message.Message):
        __slots__ = ("x", "y", "w", "h")
        X_FIELD_NUMBER: _ClassVar[int]
        Y_FIELD_NUMBER: _ClassVar[int]
        W_FIELD_NUMBER: _ClassVar[int]
        H_FIELD_NUMBER: _ClassVar[int]
        x: float
        y: float
        w: float
        h: float
        def __init__(self, x: _Optional[float] = ..., y: _Optional[float] = ..., w: _Optional[float] = ..., h: _Optional[float] = ...) -> None: ...
    class Looked(_message.Message):
        __slots__ = ("id", "shown", "error")
        ID_FIELD_NUMBER: _ClassVar[int]
        SHOWN_FIELD_NUMBER: _ClassVar[int]
        ERROR_FIELD_NUMBER: _ClassVar[int]
        id: int
        shown: _containers.RepeatedCompositeFieldContainer[CallRelayFrame.Shown]
        error: str
        def __init__(self, id: _Optional[int] = ..., shown: _Optional[_Iterable[_Union[CallRelayFrame.Shown, _Mapping]]] = ..., error: _Optional[str] = ...) -> None: ...
    class Interrupt(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Leave(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Text(_message.Message):
        __slots__ = ("seq", "text")
        SEQ_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        seq: int
        text: str
        def __init__(self, seq: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...
    class Tool(_message.Message):
        __slots__ = ("seq", "name", "state", "id", "text")
        SEQ_FIELD_NUMBER: _ClassVar[int]
        NAME_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        ID_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        seq: int
        name: str
        state: str
        id: str
        text: str
        def __init__(self, seq: _Optional[int] = ..., name: _Optional[str] = ..., state: _Optional[str] = ..., id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...
    class Turn(_message.Message):
        __slots__ = ("seq", "text", "interrupted")
        SEQ_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        INTERRUPTED_FIELD_NUMBER: _ClassVar[int]
        seq: int
        text: str
        interrupted: bool
        def __init__(self, seq: _Optional[int] = ..., text: _Optional[str] = ..., interrupted: _Optional[bool] = ...) -> None: ...
    class Left(_message.Message):
        __slots__ = ("seq", "reason", "error")
        SEQ_FIELD_NUMBER: _ClassVar[int]
        REASON_FIELD_NUMBER: _ClassVar[int]
        ERROR_FIELD_NUMBER: _ClassVar[int]
        seq: int
        reason: str
        error: str
        def __init__(self, seq: _Optional[int] = ..., reason: _Optional[str] = ..., error: _Optional[str] = ...) -> None: ...
    CALL_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    N_FIELD_NUMBER: _ClassVar[int]
    JOIN_FIELD_NUMBER: _ClassVar[int]
    JOINED_FIELD_NUMBER: _ClassVar[int]
    SAY_FIELD_NUMBER: _ClassVar[int]
    INTERRUPT_FIELD_NUMBER: _ClassVar[int]
    LEAVE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    TOOL_FIELD_NUMBER: _ClassVar[int]
    TURN_FIELD_NUMBER: _ClassVar[int]
    LEFT_FIELD_NUMBER: _ClassVar[int]
    HELLO_FIELD_NUMBER: _ClassVar[int]
    ACK_FIELD_NUMBER: _ClassVar[int]
    LOOK_FIELD_NUMBER: _ClassVar[int]
    LOOKED_FIELD_NUMBER: _ClassVar[int]
    call: _refs_pb2.CallRef
    agent: _refs_pb2.MemberRef
    n: int
    join: CallRelayFrame.Join
    joined: CallRelayFrame.Joined
    say: CallRelayFrame.Say
    interrupt: CallRelayFrame.Interrupt
    leave: CallRelayFrame.Leave
    text: CallRelayFrame.Text
    tool: CallRelayFrame.Tool
    turn: CallRelayFrame.Turn
    left: CallRelayFrame.Left
    hello: CallRelayFrame.Hello
    ack: CallRelayFrame.Ack
    look: CallRelayFrame.Look
    looked: CallRelayFrame.Looked
    def __init__(self, call: _Optional[_Union[_refs_pb2.CallRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., n: _Optional[int] = ..., join: _Optional[_Union[CallRelayFrame.Join, _Mapping]] = ..., joined: _Optional[_Union[CallRelayFrame.Joined, _Mapping]] = ..., say: _Optional[_Union[CallRelayFrame.Say, _Mapping]] = ..., interrupt: _Optional[_Union[CallRelayFrame.Interrupt, _Mapping]] = ..., leave: _Optional[_Union[CallRelayFrame.Leave, _Mapping]] = ..., text: _Optional[_Union[CallRelayFrame.Text, _Mapping]] = ..., tool: _Optional[_Union[CallRelayFrame.Tool, _Mapping]] = ..., turn: _Optional[_Union[CallRelayFrame.Turn, _Mapping]] = ..., left: _Optional[_Union[CallRelayFrame.Left, _Mapping]] = ..., hello: _Optional[_Union[CallRelayFrame.Hello, _Mapping]] = ..., ack: _Optional[_Union[CallRelayFrame.Ack, _Mapping]] = ..., look: _Optional[_Union[CallRelayFrame.Look, _Mapping]] = ..., looked: _Optional[_Union[CallRelayFrame.Looked, _Mapping]] = ...) -> None: ...

class DraftFrame(_message.Message):
    __slots__ = ("run", "call", "channel", "in_thread", "author", "words", "end")
    class Words(_message.Message):
        __slots__ = ("parts",)
        PARTS_FIELD_NUMBER: _ClassVar[int]
        parts: _containers.RepeatedCompositeFieldContainer[DraftFrame.Part]
        def __init__(self, parts: _Optional[_Iterable[_Union[DraftFrame.Part, _Mapping]]] = ...) -> None: ...
    class Part(_message.Message):
        __slots__ = ("text", "other")
        TEXT_FIELD_NUMBER: _ClassVar[int]
        OTHER_FIELD_NUMBER: _ClassVar[int]
        text: str
        other: str
        def __init__(self, text: _Optional[str] = ..., other: _Optional[str] = ...) -> None: ...
    class End(_message.Message):
        __slots__ = ("post",)
        POST_FIELD_NUMBER: _ClassVar[int]
        post: _refs_pb2.PostRef
        def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...
    RUN_FIELD_NUMBER: _ClassVar[int]
    CALL_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    WORDS_FIELD_NUMBER: _ClassVar[int]
    END_FIELD_NUMBER: _ClassVar[int]
    run: _refs_pb2.RunRef
    call: str
    channel: _refs_pb2.ChannelRef
    in_thread: _refs_pb2.PostRef
    author: _refs_pb2.MemberRef
    words: DraftFrame.Words
    end: DraftFrame.End
    def __init__(self, run: _Optional[_Union[_refs_pb2.RunRef, _Mapping]] = ..., call: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., in_thread: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., author: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., words: _Optional[_Union[DraftFrame.Words, _Mapping]] = ..., end: _Optional[_Union[DraftFrame.End, _Mapping]] = ...) -> None: ...

class DraftsHeldFrame(_message.Message):
    __slots__ = ("channels", "threads")
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    THREADS_FIELD_NUMBER: _ClassVar[int]
    channels: _containers.RepeatedCompositeFieldContainer[_refs_pb2.ChannelRef]
    threads: _containers.RepeatedCompositeFieldContainer[_refs_pb2.PostRef]
    def __init__(self, channels: _Optional[_Iterable[_Union[_refs_pb2.ChannelRef, _Mapping]]] = ..., threads: _Optional[_Iterable[_Union[_refs_pb2.PostRef, _Mapping]]] = ...) -> None: ...
