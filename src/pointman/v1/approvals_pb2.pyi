import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Approval(_message.Message):
    __slots__ = ("id", "kind", "person", "machines", "asked_by", "command", "summary", "routes", "limit", "request_sha256", "state", "created_at", "expires_at", "approved_at", "ends_at", "decided_by_device", "calls", "lasts", "asker", "setup", "upgrade", "plan")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Approval.Kind]
        KIND_COMMAND: _ClassVar[Approval.Kind]
        KIND_SETUP: _ClassVar[Approval.Kind]
        KIND_UPGRADE: _ClassVar[Approval.Kind]
        KIND_READ: _ClassVar[Approval.Kind]
    KIND_UNSPECIFIED: Approval.Kind
    KIND_COMMAND: Approval.Kind
    KIND_SETUP: Approval.Kind
    KIND_UPGRADE: Approval.Kind
    KIND_READ: Approval.Kind
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Approval.State]
        STATE_PENDING: _ClassVar[Approval.State]
        STATE_APPROVED: _ClassVar[Approval.State]
        STATE_DENIED: _ClassVar[Approval.State]
        STATE_EXPIRED: _ClassVar[Approval.State]
        STATE_DONE: _ClassVar[Approval.State]
    STATE_UNSPECIFIED: Approval.State
    STATE_PENDING: Approval.State
    STATE_APPROVED: Approval.State
    STATE_DENIED: Approval.State
    STATE_EXPIRED: Approval.State
    STATE_DONE: Approval.State
    class NeedKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        NEED_KIND_UNSPECIFIED: _ClassVar[Approval.NeedKind]
        NEED_KIND_NODE: _ClassVar[Approval.NeedKind]
        NEED_KIND_MCP: _ClassVar[Approval.NeedKind]
        NEED_KIND_HARNESS: _ClassVar[Approval.NeedKind]
        NEED_KIND_CORE: _ClassVar[Approval.NeedKind]
    NEED_KIND_UNSPECIFIED: Approval.NeedKind
    NEED_KIND_NODE: Approval.NeedKind
    NEED_KIND_MCP: Approval.NeedKind
    NEED_KIND_HARNESS: Approval.NeedKind
    NEED_KIND_CORE: Approval.NeedKind
    class NeedState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        NEED_STATE_UNSPECIFIED: _ClassVar[Approval.NeedState]
        NEED_STATE_OK: _ClassVar[Approval.NeedState]
        NEED_STATE_MISSING: _ClassVar[Approval.NeedState]
        NEED_STATE_OUTDATED: _ClassVar[Approval.NeedState]
        NEED_STATE_NOT_IN_CATALOGUE: _ClassVar[Approval.NeedState]
        NEED_STATE_UNSUPPORTED: _ClassVar[Approval.NeedState]
        NEED_STATE_UNCONNECTED: _ClassVar[Approval.NeedState]
    NEED_STATE_UNSPECIFIED: Approval.NeedState
    NEED_STATE_OK: Approval.NeedState
    NEED_STATE_MISSING: Approval.NeedState
    NEED_STATE_OUTDATED: Approval.NeedState
    NEED_STATE_NOT_IN_CATALOGUE: Approval.NeedState
    NEED_STATE_UNSUPPORTED: Approval.NeedState
    NEED_STATE_UNCONNECTED: Approval.NeedState
    class NeedAction(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        NEED_ACTION_UNSPECIFIED: _ClassVar[Approval.NeedAction]
        NEED_ACTION_ADD: _ClassVar[Approval.NeedAction]
        NEED_ACTION_INSTALL: _ClassVar[Approval.NeedAction]
        NEED_ACTION_UPGRADE: _ClassVar[Approval.NeedAction]
        NEED_ACTION_GRANT: _ClassVar[Approval.NeedAction]
        NEED_ACTION_CONNECT: _ClassVar[Approval.NeedAction]
    NEED_ACTION_UNSPECIFIED: Approval.NeedAction
    NEED_ACTION_ADD: Approval.NeedAction
    NEED_ACTION_INSTALL: Approval.NeedAction
    NEED_ACTION_UPGRADE: Approval.NeedAction
    NEED_ACTION_GRANT: Approval.NeedAction
    NEED_ACTION_CONNECT: Approval.NeedAction
    class Tier(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        TIER_UNSPECIFIED: _ClassVar[Approval.Tier]
        TIER_OFFICIAL: _ClassVar[Approval.Tier]
        TIER_VERIFIED: _ClassVar[Approval.Tier]
        TIER_COMMUNITY: _ClassVar[Approval.Tier]
    TIER_UNSPECIFIED: Approval.Tier
    TIER_OFFICIAL: Approval.Tier
    TIER_VERIFIED: Approval.Tier
    TIER_COMMUNITY: Approval.Tier
    class Route(_message.Message):
        __slots__ = ("method", "path")
        METHOD_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        method: str
        path: str
        def __init__(self, method: _Optional[str] = ..., path: _Optional[str] = ...) -> None: ...
    class Call(_message.Message):
        __slots__ = ("method", "path", "status", "at")
        METHOD_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        STATUS_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        method: str
        path: str
        status: int
        at: _timestamp_pb2.Timestamp
        def __init__(self, method: _Optional[str] = ..., path: _Optional[str] = ..., status: _Optional[int] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    class Asker(_message.Message):
        __slots__ = ("command", "tty", "pid", "at")
        COMMAND_FIELD_NUMBER: _ClassVar[int]
        TTY_FIELD_NUMBER: _ClassVar[int]
        PID_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        command: str
        tty: str
        pid: int
        at: str
        def __init__(self, command: _Optional[str] = ..., tty: _Optional[str] = ..., pid: _Optional[int] = ..., at: _Optional[str] = ...) -> None: ...
    class Setup(_message.Message):
        __slots__ = ("profile", "version", "agent", "machine", "needs", "rules", "capabilities")
        PROFILE_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        AGENT_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        NEEDS_FIELD_NUMBER: _ClassVar[int]
        RULES_FIELD_NUMBER: _ClassVar[int]
        CAPABILITIES_FIELD_NUMBER: _ClassVar[int]
        profile: _refs_pb2.ExtensionRef
        version: str
        agent: _refs_pb2.MemberRef
        machine: _refs_pb2.MachineRef
        needs: _containers.RepeatedCompositeFieldContainer[Approval.Need]
        rules: _containers.RepeatedScalarFieldContainer[str]
        capabilities: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, profile: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., version: _Optional[str] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., needs: _Optional[_Iterable[_Union[Approval.Need, _Mapping]]] = ..., rules: _Optional[_Iterable[str]] = ..., capabilities: _Optional[_Iterable[str]] = ...) -> None: ...
    class Need(_message.Message):
        __slots__ = ("id", "kind", "required", "state", "why", "version", "tier", "action", "name", "repo")
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        REQUIRED_FIELD_NUMBER: _ClassVar[int]
        STATE_FIELD_NUMBER: _ClassVar[int]
        WHY_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        TIER_FIELD_NUMBER: _ClassVar[int]
        ACTION_FIELD_NUMBER: _ClassVar[int]
        NAME_FIELD_NUMBER: _ClassVar[int]
        REPO_FIELD_NUMBER: _ClassVar[int]
        id: str
        kind: Approval.NeedKind
        required: bool
        state: Approval.NeedState
        why: str
        version: str
        tier: Approval.Tier
        action: Approval.NeedAction
        name: str
        repo: str
        def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Approval.NeedKind, str]] = ..., required: _Optional[bool] = ..., state: _Optional[_Union[Approval.NeedState, str]] = ..., why: _Optional[str] = ..., version: _Optional[str] = ..., tier: _Optional[_Union[Approval.Tier, str]] = ..., action: _Optional[_Union[Approval.NeedAction, str]] = ..., name: _Optional[str] = ..., repo: _Optional[str] = ...) -> None: ...
    class Upgrade(_message.Message):
        __slots__ = ("profile", "from_version", "to_version", "added", "persona_diff")
        PROFILE_FIELD_NUMBER: _ClassVar[int]
        FROM_VERSION_FIELD_NUMBER: _ClassVar[int]
        TO_VERSION_FIELD_NUMBER: _ClassVar[int]
        ADDED_FIELD_NUMBER: _ClassVar[int]
        PERSONA_DIFF_FIELD_NUMBER: _ClassVar[int]
        profile: _refs_pb2.ExtensionRef
        from_version: str
        to_version: str
        added: Approval.Added
        persona_diff: str
        def __init__(self, profile: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., from_version: _Optional[str] = ..., to_version: _Optional[str] = ..., added: _Optional[_Union[Approval.Added, _Mapping]] = ..., persona_diff: _Optional[str] = ...) -> None: ...
    class Added(_message.Message):
        __slots__ = ("dependencies", "rules", "capabilities")
        DEPENDENCIES_FIELD_NUMBER: _ClassVar[int]
        RULES_FIELD_NUMBER: _ClassVar[int]
        CAPABILITIES_FIELD_NUMBER: _ClassVar[int]
        dependencies: _containers.RepeatedScalarFieldContainer[str]
        rules: _containers.RepeatedScalarFieldContainer[str]
        capabilities: _containers.RepeatedScalarFieldContainer[str]
        def __init__(self, dependencies: _Optional[_Iterable[str]] = ..., rules: _Optional[_Iterable[str]] = ..., capabilities: _Optional[_Iterable[str]] = ...) -> None: ...
    class PlannedCall(_message.Message):
        __slots__ = ("method", "path", "body")
        METHOD_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        BODY_FIELD_NUMBER: _ClassVar[int]
        method: str
        path: str
        body: _struct_pb2.Struct
        def __init__(self, method: _Optional[str] = ..., path: _Optional[str] = ..., body: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    ASKED_BY_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    ROUTES_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    REQUEST_SHA256_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    APPROVED_AT_FIELD_NUMBER: _ClassVar[int]
    ENDS_AT_FIELD_NUMBER: _ClassVar[int]
    DECIDED_BY_DEVICE_FIELD_NUMBER: _ClassVar[int]
    CALLS_FIELD_NUMBER: _ClassVar[int]
    LASTS_FIELD_NUMBER: _ClassVar[int]
    ASKER_FIELD_NUMBER: _ClassVar[int]
    SETUP_FIELD_NUMBER: _ClassVar[int]
    UPGRADE_FIELD_NUMBER: _ClassVar[int]
    PLAN_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: Approval.Kind
    person: _refs_pb2.MemberRef
    machines: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    asked_by: str
    command: str
    summary: str
    routes: _containers.RepeatedCompositeFieldContainer[Approval.Route]
    limit: int
    request_sha256: str
    state: Approval.State
    created_at: _timestamp_pb2.Timestamp
    expires_at: _timestamp_pb2.Timestamp
    approved_at: _timestamp_pb2.Timestamp
    ends_at: _timestamp_pb2.Timestamp
    decided_by_device: str
    calls: _containers.RepeatedCompositeFieldContainer[Approval.Call]
    lasts: _duration_pb2.Duration
    asker: Approval.Asker
    setup: Approval.Setup
    upgrade: Approval.Upgrade
    plan: _containers.RepeatedCompositeFieldContainer[Approval.PlannedCall]
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Approval.Kind, str]] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., machines: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., asked_by: _Optional[str] = ..., command: _Optional[str] = ..., summary: _Optional[str] = ..., routes: _Optional[_Iterable[_Union[Approval.Route, _Mapping]]] = ..., limit: _Optional[int] = ..., request_sha256: _Optional[str] = ..., state: _Optional[_Union[Approval.State, str]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., approved_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., ends_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., decided_by_device: _Optional[str] = ..., calls: _Optional[_Iterable[_Union[Approval.Call, _Mapping]]] = ..., lasts: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., asker: _Optional[_Union[Approval.Asker, _Mapping]] = ..., setup: _Optional[_Union[Approval.Setup, _Mapping]] = ..., upgrade: _Optional[_Union[Approval.Upgrade, _Mapping]] = ..., plan: _Optional[_Iterable[_Union[Approval.PlannedCall, _Mapping]]] = ...) -> None: ...

class ApprovalSummary(_message.Message):
    __slots__ = ("id", "kind", "state", "summary", "person", "expires_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: Approval.Kind
    state: Approval.State
    summary: str
    person: _refs_pb2.MemberRef
    expires_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Approval.Kind, str]] = ..., state: _Optional[_Union[Approval.State, str]] = ..., summary: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
