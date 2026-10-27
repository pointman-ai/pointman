import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Client(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    CLIENT_UNSPECIFIED: _ClassVar[Client]
    CLIENT_CLAUDE: _ClassVar[Client]
    CLIENT_CODEX: _ClassVar[Client]
CLIENT_UNSPECIFIED: Client
CLIENT_CLAUDE: Client
CLIENT_CODEX: Client

class Agent(_message.Message):
    __slots__ = ("id", "handle", "name", "description", "machine", "folder", "client", "model", "tools", "resident", "limits", "behaviors", "mcp_servers", "permissions", "profile", "notes", "voice", "voice_speed", "source", "wakes", "updated_at", "updated_by")
    class Tools(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TOOLS_UNSPECIFIED: _ClassVar[Agent.Tools]
        TOOLS_BOARD: _ClassVar[Agent.Tools]
        TOOLS_ALL: _ClassVar[Agent.Tools]
    TOOLS_UNSPECIFIED: Agent.Tools
    TOOLS_BOARD: Agent.Tools
    TOOLS_ALL: Agent.Tools
    class Source(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        SOURCE_UNSPECIFIED: _ClassVar[Agent.Source]
        SOURCE_NODE: _ClassVar[Agent.Source]
        SOURCE_CORE: _ClassVar[Agent.Source]
    SOURCE_UNSPECIFIED: Agent.Source
    SOURCE_NODE: Agent.Source
    SOURCE_CORE: Agent.Source
    class Limits(_message.Message):
        __slots__ = ("max_duration", "max_budget_usd", "max_runs_per_hour")
        MAX_DURATION_FIELD_NUMBER: _ClassVar[int]
        MAX_BUDGET_USD_FIELD_NUMBER: _ClassVar[int]
        MAX_RUNS_PER_HOUR_FIELD_NUMBER: _ClassVar[int]
        max_duration: _duration_pb2.Duration
        max_budget_usd: float
        max_runs_per_hour: int
        def __init__(self, max_duration: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., max_budget_usd: _Optional[float] = ..., max_runs_per_hour: _Optional[int] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    CLIENT_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    TOOLS_FIELD_NUMBER: _ClassVar[int]
    RESIDENT_FIELD_NUMBER: _ClassVar[int]
    LIMITS_FIELD_NUMBER: _ClassVar[int]
    BEHAVIORS_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    PERMISSIONS_FIELD_NUMBER: _ClassVar[int]
    PROFILE_FIELD_NUMBER: _ClassVar[int]
    NOTES_FIELD_NUMBER: _ClassVar[int]
    VOICE_FIELD_NUMBER: _ClassVar[int]
    VOICE_SPEED_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    WAKES_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_BY_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemberId
    handle: str
    name: str
    description: str
    machine: _ids_pb2.MachineId
    folder: str
    client: Client
    model: str
    tools: Agent.Tools
    resident: bool
    limits: Agent.Limits
    behaviors: _containers.RepeatedCompositeFieldContainer[_ids_pb2.ExtensionId]
    mcp_servers: _containers.RepeatedScalarFieldContainer[str]
    permissions: _containers.RepeatedScalarFieldContainer[str]
    profile: _ids_pb2.ExtensionId
    notes: str
    voice: str
    voice_speed: float
    source: Agent.Source
    wakes: bool
    updated_at: _timestamp_pb2.Timestamp
    updated_by: _ids_pb2.MemberId
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., handle: _Optional[str] = ..., name: _Optional[str] = ..., description: _Optional[str] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., folder: _Optional[str] = ..., client: _Optional[_Union[Client, str]] = ..., model: _Optional[str] = ..., tools: _Optional[_Union[Agent.Tools, str]] = ..., resident: _Optional[bool] = ..., limits: _Optional[_Union[Agent.Limits, _Mapping]] = ..., behaviors: _Optional[_Iterable[_Union[_ids_pb2.ExtensionId, _Mapping]]] = ..., mcp_servers: _Optional[_Iterable[str]] = ..., permissions: _Optional[_Iterable[str]] = ..., profile: _Optional[_Union[_ids_pb2.ExtensionId, _Mapping]] = ..., notes: _Optional[str] = ..., voice: _Optional[str] = ..., voice_speed: _Optional[float] = ..., source: _Optional[_Union[Agent.Source, str]] = ..., wakes: _Optional[bool] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ...) -> None: ...

class UnregisteredAgent(_message.Message):
    __slots__ = ("id", "handle", "session", "open", "machine", "folder", "last_post_at", "renamed_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_AT_FIELD_NUMBER: _ClassVar[int]
    RENAMED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemberId
    handle: str
    session: bool
    open: bool
    machine: _ids_pb2.MachineId
    folder: str
    last_post_at: _timestamp_pb2.Timestamp
    renamed_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., handle: _Optional[str] = ..., session: _Optional[bool] = ..., open: _Optional[bool] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., folder: _Optional[str] = ..., last_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., renamed_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class Run(_message.Message):
    __slots__ = ("id", "agent", "state", "channel", "thread", "trigger", "started_at", "finished_at", "activity", "steps", "summary", "error", "cost_usd", "item")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Run.State]
        STATE_RUNNING: _ClassVar[Run.State]
        STATE_CANCELLING: _ClassVar[Run.State]
        STATE_DONE: _ClassVar[Run.State]
        STATE_FAILED: _ClassVar[Run.State]
        STATE_CANCELLED: _ClassVar[Run.State]
    STATE_UNSPECIFIED: Run.State
    STATE_RUNNING: Run.State
    STATE_CANCELLING: Run.State
    STATE_DONE: Run.State
    STATE_FAILED: Run.State
    STATE_CANCELLED: Run.State
    ID_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    TRIGGER_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    FINISHED_AT_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    COST_USD_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.RunId
    agent: _ids_pb2.MemberId
    state: Run.State
    channel: _ids_pb2.ChannelId
    thread: _ids_pb2.ThreadId
    trigger: _ids_pb2.PostId
    started_at: _timestamp_pb2.Timestamp
    finished_at: _timestamp_pb2.Timestamp
    activity: str
    steps: int
    summary: str
    error: str
    cost_usd: float
    item: RunItem
    def __init__(self, id: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ..., agent: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., state: _Optional[_Union[Run.State, str]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., trigger: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., finished_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., activity: _Optional[str] = ..., steps: _Optional[int] = ..., summary: _Optional[str] = ..., error: _Optional[str] = ..., cost_usd: _Optional[float] = ..., item: _Optional[_Union[RunItem, _Mapping]] = ...) -> None: ...

class RunSummary(_message.Message):
    __slots__ = ("id", "agent", "state", "thread", "activity", "started_at", "finished_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_FIELD_NUMBER: _ClassVar[int]
    FINISHED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.RunId
    agent: _ids_pb2.MemberId
    state: Run.State
    thread: _ids_pb2.ThreadId
    activity: str
    started_at: _timestamp_pb2.Timestamp
    finished_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ..., agent: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., state: _Optional[_Union[Run.State, str]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., activity: _Optional[str] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., finished_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class RunItem(_message.Message):
    __slots__ = ("item", "how")
    class How(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        HOW_UNSPECIFIED: _ClassVar[RunItem.How]
        HOW_THREAD: _ClassVar[RunItem.How]
        HOW_CHANGED: _ClassVar[RunItem.How]
        HOW_MENTIONED: _ClassVar[RunItem.How]
    HOW_UNSPECIFIED: RunItem.How
    HOW_THREAD: RunItem.How
    HOW_CHANGED: RunItem.How
    HOW_MENTIONED: RunItem.How
    ITEM_FIELD_NUMBER: _ClassVar[int]
    HOW_FIELD_NUMBER: _ClassVar[int]
    item: _projects_pb2.ItemRef
    how: RunItem.How
    def __init__(self, item: _Optional[_Union[_projects_pb2.ItemRef, _Mapping]] = ..., how: _Optional[_Union[RunItem.How, str]] = ...) -> None: ...

class RunActivity(_message.Message):
    __slots__ = ("at", "activity", "steps")
    AT_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    at: _timestamp_pb2.Timestamp
    activity: str
    steps: int
    def __init__(self, at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., activity: _Optional[str] = ..., steps: _Optional[int] = ...) -> None: ...

class AtWork(_message.Message):
    __slots__ = ("agent", "machine", "how", "state", "run", "channel", "thread", "activity", "since", "active_at", "item", "recent")
    class How(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        HOW_UNSPECIFIED: _ClassVar[AtWork.How]
        HOW_RUN: _ClassVar[AtWork.How]
        HOW_SESSION: _ClassVar[AtWork.How]
    HOW_UNSPECIFIED: AtWork.How
    HOW_RUN: AtWork.How
    HOW_SESSION: AtWork.How
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[AtWork.State]
        STATE_WORKING: _ClassVar[AtWork.State]
        STATE_WAITING: _ClassVar[AtWork.State]
        STATE_IDLE: _ClassVar[AtWork.State]
    STATE_UNSPECIFIED: AtWork.State
    STATE_WORKING: AtWork.State
    STATE_WAITING: AtWork.State
    STATE_IDLE: AtWork.State
    class Recent(_message.Message):
        __slots__ = ("text", "at")
        TEXT_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        text: str
        at: _timestamp_pb2.Timestamp
        def __init__(self, text: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    AGENT_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    HOW_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    RUN_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    SINCE_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_AT_FIELD_NUMBER: _ClassVar[int]
    ITEM_FIELD_NUMBER: _ClassVar[int]
    RECENT_FIELD_NUMBER: _ClassVar[int]
    agent: _ids_pb2.MemberId
    machine: _ids_pb2.MachineId
    how: AtWork.How
    state: AtWork.State
    run: _ids_pb2.RunId
    channel: _ids_pb2.ChannelId
    thread: _ids_pb2.ThreadId
    activity: str
    since: _timestamp_pb2.Timestamp
    active_at: _timestamp_pb2.Timestamp
    item: RunItem
    recent: _containers.RepeatedCompositeFieldContainer[AtWork.Recent]
    def __init__(self, agent: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., how: _Optional[_Union[AtWork.How, str]] = ..., state: _Optional[_Union[AtWork.State, str]] = ..., run: _Optional[_Union[_ids_pb2.RunId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., activity: _Optional[str] = ..., since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., active_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., item: _Optional[_Union[RunItem, _Mapping]] = ..., recent: _Optional[_Iterable[_Union[AtWork.Recent, _Mapping]]] = ...) -> None: ...

class Available(_message.Message):
    __slots__ = ("member", "status", "registered", "activity", "description", "machine", "last_active_at", "in_thread_at", "in_channel_at", "last_post", "score", "out_of_usage", "out_of_usage_until")
    class Status(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATUS_UNSPECIFIED: _ClassVar[Available.Status]
        STATUS_WORKING: _ClassVar[Available.Status]
        STATUS_LIVE: _ClassVar[Available.Status]
        STATUS_WAKES: _ClassVar[Available.Status]
    STATUS_UNSPECIFIED: Available.Status
    STATUS_WORKING: Available.Status
    STATUS_LIVE: Available.Status
    STATUS_WAKES: Available.Status
    class LastPost(_message.Message):
        __slots__ = ("channel", "thread", "at")
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        THREAD_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        channel: _ids_pb2.ChannelId
        thread: _ids_pb2.ThreadId
        at: _timestamp_pb2.Timestamp
        def __init__(self, channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    REGISTERED_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    LAST_ACTIVE_AT_FIELD_NUMBER: _ClassVar[int]
    IN_THREAD_AT_FIELD_NUMBER: _ClassVar[int]
    IN_CHANNEL_AT_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_FIELD_NUMBER: _ClassVar[int]
    SCORE_FIELD_NUMBER: _ClassVar[int]
    OUT_OF_USAGE_FIELD_NUMBER: _ClassVar[int]
    OUT_OF_USAGE_UNTIL_FIELD_NUMBER: _ClassVar[int]
    member: _ids_pb2.MemberId
    status: Available.Status
    registered: bool
    activity: str
    description: str
    machine: _ids_pb2.MachineId
    last_active_at: _timestamp_pb2.Timestamp
    in_thread_at: _timestamp_pb2.Timestamp
    in_channel_at: _timestamp_pb2.Timestamp
    last_post: Available.LastPost
    score: float
    out_of_usage: bool
    out_of_usage_until: _timestamp_pb2.Timestamp
    def __init__(self, member: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., status: _Optional[_Union[Available.Status, str]] = ..., registered: _Optional[bool] = ..., activity: _Optional[str] = ..., description: _Optional[str] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., last_active_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., in_thread_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., in_channel_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_post: _Optional[_Union[Available.LastPost, _Mapping]] = ..., score: _Optional[float] = ..., out_of_usage: _Optional[bool] = ..., out_of_usage_until: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
