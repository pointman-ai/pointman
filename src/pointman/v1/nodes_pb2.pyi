import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import node_settings_pb2 as _node_settings_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Node(_message.Message):
    __slots__ = ("id", "name", "machine", "platform", "version", "online", "last_seen_at", "disk_free_gb", "opens", "via", "kinds", "extensions", "publishing", "sessions", "usage", "settings", "settings_version", "awake")
    class Via(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        VIA_UNSPECIFIED: _ClassVar[Node.Via]
        VIA_STREAM: _ClassVar[Node.Via]
        VIA_HTTP: _ClassVar[Node.Via]
    VIA_UNSPECIFIED: Node.Via
    VIA_STREAM: Node.Via
    VIA_HTTP: Node.Via
    class Extension(_message.Message):
        __slots__ = ("id", "version", "state", "credentials")
        ID_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        CREDENTIALS_FIELD_NUMBER: _ClassVar[int]
        id: str
        version: str
        state: str
        credentials: _containers.RepeatedCompositeFieldContainer[Node.Credential]
        def __init__(self, id: _Optional[str] = ..., version: _Optional[str] = ..., state: _Optional[str] = ..., credentials: _Optional[_Iterable[_Union[Node.Credential, _Mapping]]] = ...) -> None: ...
    class Credential(_message.Message):
        __slots__ = ("id", "title", "help", "secret", "value", "placeholder", "needed", "have", "sign_in", "fields", "open")
        class Field(_message.Message):
            __slots__ = ("name", "title", "value", "placeholder", "plain", "optional")
            NAME_FIELD_NUMBER: _ClassVar[int]
            TITLE_FIELD_NUMBER: _ClassVar[int]
            VALUE_FIELD_NUMBER: _ClassVar[int]
            PLACEHOLDER_FIELD_NUMBER: _ClassVar[int]
            PLAIN_FIELD_NUMBER: _ClassVar[int]
            OPTIONAL_FIELD_NUMBER: _ClassVar[int]
            name: str
            title: str
            value: str
            placeholder: str
            plain: bool
            optional: bool
            def __init__(self, name: _Optional[str] = ..., title: _Optional[str] = ..., value: _Optional[str] = ..., placeholder: _Optional[str] = ..., plain: _Optional[bool] = ..., optional: _Optional[bool] = ...) -> None: ...
        ID_FIELD_NUMBER: _ClassVar[int]
        TITLE_FIELD_NUMBER: _ClassVar[int]
        HELP_FIELD_NUMBER: _ClassVar[int]
        SECRET_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        PLACEHOLDER_FIELD_NUMBER: _ClassVar[int]
        NEEDED_FIELD_NUMBER: _ClassVar[int]
        HAVE_FIELD_NUMBER: _ClassVar[int]
        SIGN_IN_FIELD_NUMBER: _ClassVar[int]
        FIELDS_FIELD_NUMBER: _ClassVar[int]
        OPEN_FIELD_NUMBER: _ClassVar[int]
        id: str
        title: str
        help: str
        secret: _refs_pb2.SecretRef
        value: str
        placeholder: str
        needed: int
        have: int
        sign_in: bool
        fields: _containers.RepeatedCompositeFieldContainer[Node.Credential.Field]
        open: bool
        def __init__(self, id: _Optional[str] = ..., title: _Optional[str] = ..., help: _Optional[str] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., value: _Optional[str] = ..., placeholder: _Optional[str] = ..., needed: _Optional[int] = ..., have: _Optional[int] = ..., sign_in: _Optional[bool] = ..., fields: _Optional[_Iterable[_Union[Node.Credential.Field, _Mapping]]] = ..., open: _Optional[bool] = ...) -> None: ...
    class Publishing(_message.Message):
        __slots__ = ("root", "waiting", "queued", "published", "failed", "active", "failures")
        class Active(_message.Message):
            __slots__ = ("path", "stage", "progress", "started_at")
            PATH_FIELD_NUMBER: _ClassVar[int]
            STAGE_FIELD_NUMBER: _ClassVar[int]
            PROGRESS_FIELD_NUMBER: _ClassVar[int]
            STARTED_AT_FIELD_NUMBER: _ClassVar[int]
            path: str
            stage: str
            progress: float
            started_at: _timestamp_pb2.Timestamp
            def __init__(self, path: _Optional[str] = ..., stage: _Optional[str] = ..., progress: _Optional[float] = ..., started_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
        class Failure(_message.Message):
            __slots__ = ("path", "error", "attempts")
            PATH_FIELD_NUMBER: _ClassVar[int]
            ERROR_FIELD_NUMBER: _ClassVar[int]
            ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
            path: str
            error: str
            attempts: int
            def __init__(self, path: _Optional[str] = ..., error: _Optional[str] = ..., attempts: _Optional[int] = ...) -> None: ...
        ROOT_FIELD_NUMBER: _ClassVar[int]
        WAITING_FIELD_NUMBER: _ClassVar[int]
        QUEUED_FIELD_NUMBER: _ClassVar[int]
        PUBLISHED_FIELD_NUMBER: _ClassVar[int]
        FAILED_FIELD_NUMBER: _ClassVar[int]
        ACTIVE_FIELD_NUMBER: _ClassVar[int]
        FAILURES_FIELD_NUMBER: _ClassVar[int]
        root: str
        waiting: int
        queued: int
        published: int
        failed: int
        active: _containers.RepeatedCompositeFieldContainer[Node.Publishing.Active]
        failures: _containers.RepeatedCompositeFieldContainer[Node.Publishing.Failure]
        def __init__(self, root: _Optional[str] = ..., waiting: _Optional[int] = ..., queued: _Optional[int] = ..., published: _Optional[int] = ..., failed: _Optional[int] = ..., active: _Optional[_Iterable[_Union[Node.Publishing.Active, _Mapping]]] = ..., failures: _Optional[_Iterable[_Union[Node.Publishing.Failure, _Mapping]]] = ...) -> None: ...
    class ResidentSession(_message.Message):
        __slots__ = ("agent", "state", "state_since")
        class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            STATE_UNSPECIFIED: _ClassVar[Node.ResidentSession.State]
            STATE_WORKING: _ClassVar[Node.ResidentSession.State]
            STATE_IDLE: _ClassVar[Node.ResidentSession.State]
            STATE_BLOCKED: _ClassVar[Node.ResidentSession.State]
            STATE_EXITED: _ClassVar[Node.ResidentSession.State]
            STATE_MISSING: _ClassVar[Node.ResidentSession.State]
            STATE_STOPPING: _ClassVar[Node.ResidentSession.State]
        STATE_UNSPECIFIED: Node.ResidentSession.State
        STATE_WORKING: Node.ResidentSession.State
        STATE_IDLE: Node.ResidentSession.State
        STATE_BLOCKED: Node.ResidentSession.State
        STATE_EXITED: Node.ResidentSession.State
        STATE_MISSING: Node.ResidentSession.State
        STATE_STOPPING: Node.ResidentSession.State
        AGENT_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        STATE_SINCE_FIELD_NUMBER: _ClassVar[int]
        agent: _refs_pb2.MemberRef
        state: Node.ResidentSession.State
        state_since: _timestamp_pb2.Timestamp
        def __init__(self, agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[_Union[Node.ResidentSession.State, str]] = ..., state_since: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    class SessionUsage(_message.Message):
        __slots__ = ("who", "agent", "ram_mb", "procs", "top", "scratch_mb", "scratch_partial", "seen_at")
        class Process(_message.Message):
            __slots__ = ("name", "mb")
            NAME_FIELD_NUMBER: _ClassVar[int]
            MB_FIELD_NUMBER: _ClassVar[int]
            name: str
            mb: float
            def __init__(self, name: _Optional[str] = ..., mb: _Optional[float] = ...) -> None: ...
        WHO_FIELD_NUMBER: _ClassVar[int]
        AGENT_FIELD_NUMBER: _ClassVar[int]
        RAM_MB_FIELD_NUMBER: _ClassVar[int]
        PROCS_FIELD_NUMBER: _ClassVar[int]
        TOP_FIELD_NUMBER: _ClassVar[int]
        SCRATCH_MB_FIELD_NUMBER: _ClassVar[int]
        SCRATCH_PARTIAL_FIELD_NUMBER: _ClassVar[int]
        SEEN_AT_FIELD_NUMBER: _ClassVar[int]
        who: str
        agent: bool
        ram_mb: float
        procs: int
        top: _containers.RepeatedCompositeFieldContainer[Node.SessionUsage.Process]
        scratch_mb: float
        scratch_partial: bool
        seen_at: _timestamp_pb2.Timestamp
        def __init__(self, who: _Optional[str] = ..., agent: _Optional[bool] = ..., ram_mb: _Optional[float] = ..., procs: _Optional[int] = ..., top: _Optional[_Iterable[_Union[Node.SessionUsage.Process, _Mapping]]] = ..., scratch_mb: _Optional[float] = ..., scratch_partial: _Optional[bool] = ..., seen_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    PLATFORM_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    ONLINE_FIELD_NUMBER: _ClassVar[int]
    LAST_SEEN_AT_FIELD_NUMBER: _ClassVar[int]
    DISK_FREE_GB_FIELD_NUMBER: _ClassVar[int]
    OPENS_FIELD_NUMBER: _ClassVar[int]
    VIA_FIELD_NUMBER: _ClassVar[int]
    KINDS_FIELD_NUMBER: _ClassVar[int]
    EXTENSIONS_FIELD_NUMBER: _ClassVar[int]
    PUBLISHING_FIELD_NUMBER: _ClassVar[int]
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    USAGE_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_FIELD_NUMBER: _ClassVar[int]
    SETTINGS_VERSION_FIELD_NUMBER: _ClassVar[int]
    AWAKE_FIELD_NUMBER: _ClassVar[int]
    id: str
    name: str
    machine: _refs_pb2.MachineRef
    platform: str
    version: str
    online: bool
    last_seen_at: _timestamp_pb2.Timestamp
    disk_free_gb: float
    opens: _containers.RepeatedScalarFieldContainer[str]
    via: Node.Via
    kinds: _containers.RepeatedScalarFieldContainer[str]
    extensions: _containers.RepeatedCompositeFieldContainer[Node.Extension]
    publishing: Node.Publishing
    sessions: _containers.RepeatedCompositeFieldContainer[Node.ResidentSession]
    usage: _containers.RepeatedCompositeFieldContainer[Node.SessionUsage]
    settings: _node_settings_pb2.NodeSettings
    settings_version: str
    awake: _node_settings_pb2.KeepAwakeStatus
    def __init__(self, id: _Optional[str] = ..., name: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., platform: _Optional[str] = ..., version: _Optional[str] = ..., online: _Optional[bool] = ..., last_seen_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., disk_free_gb: _Optional[float] = ..., opens: _Optional[_Iterable[str]] = ..., via: _Optional[_Union[Node.Via, str]] = ..., kinds: _Optional[_Iterable[str]] = ..., extensions: _Optional[_Iterable[_Union[Node.Extension, _Mapping]]] = ..., publishing: _Optional[_Union[Node.Publishing, _Mapping]] = ..., sessions: _Optional[_Iterable[_Union[Node.ResidentSession, _Mapping]]] = ..., usage: _Optional[_Iterable[_Union[Node.SessionUsage, _Mapping]]] = ..., settings: _Optional[_Union[_node_settings_pb2.NodeSettings, _Mapping]] = ..., settings_version: _Optional[str] = ..., awake: _Optional[_Union[_node_settings_pb2.KeepAwakeStatus, _Mapping]] = ...) -> None: ...

class Machine(_message.Message):
    __slots__ = ("name", "id", "state", "fingerprint", "approved_fingerprint", "sent_at", "approved_at", "approved_by", "key", "devices")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Machine.State]
        STATE_APPROVED: _ClassVar[Machine.State]
        STATE_PENDING: _ClassVar[Machine.State]
        STATE_CHANGED: _ClassVar[Machine.State]
        STATE_REJECTED: _ClassVar[Machine.State]
    STATE_UNSPECIFIED: Machine.State
    STATE_APPROVED: Machine.State
    STATE_PENDING: Machine.State
    STATE_CHANGED: Machine.State
    STATE_REJECTED: Machine.State
    NAME_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    FINGERPRINT_FIELD_NUMBER: _ClassVar[int]
    APPROVED_FINGERPRINT_FIELD_NUMBER: _ClassVar[int]
    SENT_AT_FIELD_NUMBER: _ClassVar[int]
    APPROVED_AT_FIELD_NUMBER: _ClassVar[int]
    APPROVED_BY_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    DEVICES_FIELD_NUMBER: _ClassVar[int]
    name: str
    id: str
    state: Machine.State
    fingerprint: str
    approved_fingerprint: str
    sent_at: _timestamp_pb2.Timestamp
    approved_at: _timestamp_pb2.Timestamp
    approved_by: _refs_pb2.MemberRef
    key: str
    devices: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, name: _Optional[str] = ..., id: _Optional[str] = ..., state: _Optional[_Union[Machine.State, str]] = ..., fingerprint: _Optional[str] = ..., approved_fingerprint: _Optional[str] = ..., sent_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., approved_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., approved_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., key: _Optional[str] = ..., devices: _Optional[_Iterable[str]] = ...) -> None: ...

class AwakeSession(_message.Message):
    __slots__ = ("machine", "session")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    session: _node_settings_pb2.KeepAwake.Session
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., session: _Optional[_Union[_node_settings_pb2.KeepAwake.Session, _Mapping]] = ...) -> None: ...

class MachineSummary(_message.Message):
    __slots__ = ("name", "id", "state", "online", "last_seen_at", "platform")
    NAME_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ONLINE_FIELD_NUMBER: _ClassVar[int]
    LAST_SEEN_AT_FIELD_NUMBER: _ClassVar[int]
    PLATFORM_FIELD_NUMBER: _ClassVar[int]
    name: str
    id: str
    state: Machine.State
    online: bool
    last_seen_at: _timestamp_pb2.Timestamp
    platform: str
    def __init__(self, name: _Optional[str] = ..., id: _Optional[str] = ..., state: _Optional[_Union[Machine.State, str]] = ..., online: _Optional[bool] = ..., last_seen_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., platform: _Optional[str] = ...) -> None: ...

class Health(_message.Message):
    __slots__ = ("machine", "reported_at", "stale", "parts", "summary")
    class Action(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ACTION_UNSPECIFIED: _ClassVar[Health.Action]
        ACTION_UPDATE: _ClassVar[Health.Action]
        ACTION_AUTH: _ClassVar[Health.Action]
        ACTION_RESTART: _ClassVar[Health.Action]
        ACTION_CHECK: _ClassVar[Health.Action]
    ACTION_UNSPECIFIED: Health.Action
    ACTION_UPDATE: Health.Action
    ACTION_AUTH: Health.Action
    ACTION_RESTART: Health.Action
    ACTION_CHECK: Health.Action
    class Part(_message.Message):
        __slots__ = ("id", "kind", "parent", "name", "version", "latest", "state", "needs", "why", "person", "want", "pending")
        class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            STATE_UNSPECIFIED: _ClassVar[Health.Part.State]
            STATE_OK: _ClassVar[Health.Part.State]
            STATE_FAILING: _ClassVar[Health.Part.State]
            STATE_STOPPED: _ClassVar[Health.Part.State]
        STATE_UNSPECIFIED: Health.Part.State
        STATE_OK: Health.Part.State
        STATE_FAILING: Health.Part.State
        STATE_STOPPED: Health.Part.State
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        PARENT_FIELD_NUMBER: _ClassVar[int]
        NAME_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        LATEST_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        NEEDS_FIELD_NUMBER: _ClassVar[int]
        WHY_FIELD_NUMBER: _ClassVar[int]
        PERSON_FIELD_NUMBER: _ClassVar[int]
        WANT_FIELD_NUMBER: _ClassVar[int]
        PENDING_FIELD_NUMBER: _ClassVar[int]
        id: str
        kind: str
        parent: str
        name: str
        version: str
        latest: str
        state: Health.Part.State
        needs: _containers.RepeatedScalarFieldContainer[Health.Action]
        why: str
        person: _refs_pb2.MemberRef
        want: str
        pending: str
        def __init__(self, id: _Optional[str] = ..., kind: _Optional[str] = ..., parent: _Optional[str] = ..., name: _Optional[str] = ..., version: _Optional[str] = ..., latest: _Optional[str] = ..., state: _Optional[_Union[Health.Part.State, str]] = ..., needs: _Optional[_Iterable[_Union[Health.Action, str]]] = ..., why: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., want: _Optional[str] = ..., pending: _Optional[str] = ...) -> None: ...
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    REPORTED_AT_FIELD_NUMBER: _ClassVar[int]
    STALE_FIELD_NUMBER: _ClassVar[int]
    PARTS_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    reported_at: _timestamp_pb2.Timestamp
    stale: bool
    parts: _containers.RepeatedCompositeFieldContainer[Health.Part]
    summary: str
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., reported_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., stale: _Optional[bool] = ..., parts: _Optional[_Iterable[_Union[Health.Part, _Mapping]]] = ..., summary: _Optional[str] = ...) -> None: ...

class HealthJob(_message.Message):
    __slots__ = ("job", "machine", "part", "action")
    JOB_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    PART_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    job: _refs_pb2.JobRef
    machine: _refs_pb2.MachineRef
    part: str
    action: Health.Action
    def __init__(self, job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., part: _Optional[str] = ..., action: _Optional[_Union[Health.Action, str]] = ...) -> None: ...
