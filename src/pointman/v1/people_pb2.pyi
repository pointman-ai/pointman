import datetime

from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Member(_message.Message):
    __slots__ = ("id", "kind", "handle", "name", "description", "role", "online", "machine", "last_seen_at", "despawned_at", "avatar_url", "session", "unlock_all", "extension", "harness", "mention", "despawned_by")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Member.Kind]
        KIND_PERSON: _ClassVar[Member.Kind]
        KIND_AGENT: _ClassVar[Member.Kind]
        KIND_ROBOT: _ClassVar[Member.Kind]
    KIND_UNSPECIFIED: Member.Kind
    KIND_PERSON: Member.Kind
    KIND_AGENT: Member.Kind
    KIND_ROBOT: Member.Kind
    class Role(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ROLE_UNSPECIFIED: _ClassVar[Member.Role]
        ROLE_MEMBER: _ClassVar[Member.Role]
        ROLE_OWNER: _ClassVar[Member.Role]
        ROLE_ADMIN: _ClassVar[Member.Role]
        ROLE_GUEST: _ClassVar[Member.Role]
        ROLE_AGENT: _ClassVar[Member.Role]
    ROLE_UNSPECIFIED: Member.Role
    ROLE_MEMBER: Member.Role
    ROLE_OWNER: Member.Role
    ROLE_ADMIN: Member.Role
    ROLE_GUEST: Member.Role
    ROLE_AGENT: Member.Role
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    ONLINE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    LAST_SEEN_AT_FIELD_NUMBER: _ClassVar[int]
    DESPAWNED_AT_FIELD_NUMBER: _ClassVar[int]
    AVATAR_URL_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    UNLOCK_ALL_FIELD_NUMBER: _ClassVar[int]
    EXTENSION_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    MENTION_FIELD_NUMBER: _ClassVar[int]
    DESPAWNED_BY_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: Member.Kind
    handle: str
    name: str
    description: str
    role: Member.Role
    online: bool
    machine: _refs_pb2.MachineRef
    last_seen_at: _timestamp_pb2.Timestamp
    despawned_at: _timestamp_pb2.Timestamp
    avatar_url: str
    session: AgentSession
    unlock_all: bool
    extension: _refs_pb2.ExtensionRef
    harness: _refs_pb2.ExtensionRef
    mention: str
    despawned_by: _refs_pb2.MemberRef
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Member.Kind, str]] = ..., handle: _Optional[str] = ..., name: _Optional[str] = ..., description: _Optional[str] = ..., role: _Optional[_Union[Member.Role, str]] = ..., online: _Optional[bool] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., last_seen_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., despawned_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., avatar_url: _Optional[str] = ..., session: _Optional[_Union[AgentSession, _Mapping]] = ..., unlock_all: _Optional[bool] = ..., extension: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., harness: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., mention: _Optional[str] = ..., despawned_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ...) -> None: ...

class AgentSession(_message.Message):
    __slots__ = ("machine", "folder", "open", "parent", "agent", "session_id")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    OPEN_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    folder: str
    open: bool
    parent: _refs_pb2.MemberRef
    agent: _refs_pb2.MemberRef
    session_id: str
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., folder: _Optional[str] = ..., open: _Optional[bool] = ..., parent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., session_id: _Optional[str] = ...) -> None: ...

class MemberSummary(_message.Message):
    __slots__ = ("id", "kind", "handle", "name", "avatar_url", "harness")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    AVATAR_URL_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    id: str
    kind: Member.Kind
    handle: str
    name: str
    avatar_url: str
    harness: _refs_pb2.ExtensionRef
    def __init__(self, id: _Optional[str] = ..., kind: _Optional[_Union[Member.Kind, str]] = ..., handle: _Optional[str] = ..., name: _Optional[str] = ..., avatar_url: _Optional[str] = ..., harness: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ...) -> None: ...

class Device(_message.Message):
    __slots__ = ("id", "label", "kind", "fingerprint", "state", "approved_by", "created_at", "key", "current", "name", "shares", "roots_on", "app")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Device.Kind]
        KIND_MOBILE: _ClassVar[Device.Kind]
        KIND_DESKTOP: _ClassVar[Device.Kind]
        KIND_MACHINE: _ClassVar[Device.Kind]
    KIND_UNSPECIFIED: Device.Kind
    KIND_MOBILE: Device.Kind
    KIND_DESKTOP: Device.Kind
    KIND_MACHINE: Device.Kind
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Device.State]
        STATE_WAITING: _ClassVar[Device.State]
        STATE_ROOT: _ClassVar[Device.State]
        STATE_JOINED: _ClassVar[Device.State]
    STATE_UNSPECIFIED: Device.State
    STATE_WAITING: Device.State
    STATE_ROOT: Device.State
    STATE_JOINED: Device.State
    ID_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    FINGERPRINT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    APPROVED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    CURRENT_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    SHARES_FIELD_NUMBER: _ClassVar[int]
    ROOTS_ON_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    id: str
    label: str
    kind: Device.Kind
    fingerprint: str
    state: Device.State
    approved_by: str
    created_at: _timestamp_pb2.Timestamp
    key: str
    current: bool
    name: str
    shares: bool
    roots_on: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    app: _refs_pb2.AppRef
    def __init__(self, id: _Optional[str] = ..., label: _Optional[str] = ..., kind: _Optional[_Union[Device.Kind, str]] = ..., fingerprint: _Optional[str] = ..., state: _Optional[_Union[Device.State, str]] = ..., approved_by: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., key: _Optional[str] = ..., current: _Optional[bool] = ..., name: _Optional[str] = ..., shares: _Optional[bool] = ..., roots_on: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., app: _Optional[_Union[_refs_pb2.AppRef, _Mapping]] = ...) -> None: ...
