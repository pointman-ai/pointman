import datetime

from google.api import resource_pb2 as _resource_pb2
from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Member(_message.Message):
    __slots__ = ("id", "kind", "handle", "name", "description", "role", "avatar", "machine", "online", "last_seen_at", "despawned_at")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Member.Kind]
        KIND_PERSON: _ClassVar[Member.Kind]
        KIND_AGENT: _ClassVar[Member.Kind]
    KIND_UNSPECIFIED: Member.Kind
    KIND_PERSON: Member.Kind
    KIND_AGENT: Member.Kind
    class Role(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ROLE_UNSPECIFIED: _ClassVar[Member.Role]
        ROLE_MEMBER: _ClassVar[Member.Role]
        ROLE_OWNER: _ClassVar[Member.Role]
        ROLE_ADMIN: _ClassVar[Member.Role]
        ROLE_GUEST: _ClassVar[Member.Role]
    ROLE_UNSPECIFIED: Member.Role
    ROLE_MEMBER: Member.Role
    ROLE_OWNER: Member.Role
    ROLE_ADMIN: Member.Role
    ROLE_GUEST: Member.Role
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    AVATAR_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    ONLINE_FIELD_NUMBER: _ClassVar[int]
    LAST_SEEN_AT_FIELD_NUMBER: _ClassVar[int]
    DESPAWNED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemberId
    kind: Member.Kind
    handle: str
    name: str
    description: str
    role: Member.Role
    avatar: _ids_pb2.FileId
    machine: _ids_pb2.MachineId
    online: bool
    last_seen_at: _timestamp_pb2.Timestamp
    despawned_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., kind: _Optional[_Union[Member.Kind, str]] = ..., handle: _Optional[str] = ..., name: _Optional[str] = ..., description: _Optional[str] = ..., role: _Optional[_Union[Member.Role, str]] = ..., avatar: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., online: _Optional[bool] = ..., last_seen_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., despawned_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class MemberRef(_message.Message):
    __slots__ = ("id", "handle")
    ID_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemberId
    handle: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., handle: _Optional[str] = ...) -> None: ...

class MemberSummary(_message.Message):
    __slots__ = ("id", "kind", "handle", "name", "avatar")
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    HANDLE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    AVATAR_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemberId
    kind: Member.Kind
    handle: str
    name: str
    avatar: _ids_pb2.FileId
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., kind: _Optional[_Union[Member.Kind, str]] = ..., handle: _Optional[str] = ..., name: _Optional[str] = ..., avatar: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ...) -> None: ...

class Device(_message.Message):
    __slots__ = ("id", "owner", "name", "kind", "fingerprint", "state", "approved_by", "created_at")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Device.Kind]
        KIND_PHONE: _ClassVar[Device.Kind]
        KIND_TABLET: _ClassVar[Device.Kind]
        KIND_MAC: _ClassVar[Device.Kind]
        KIND_OTHER: _ClassVar[Device.Kind]
    KIND_UNSPECIFIED: Device.Kind
    KIND_PHONE: Device.Kind
    KIND_TABLET: Device.Kind
    KIND_MAC: Device.Kind
    KIND_OTHER: Device.Kind
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Device.State]
        STATE_PENDING: _ClassVar[Device.State]
        STATE_TRUSTED: _ClassVar[Device.State]
        STATE_REVOKED: _ClassVar[Device.State]
    STATE_UNSPECIFIED: Device.State
    STATE_PENDING: Device.State
    STATE_TRUSTED: Device.State
    STATE_REVOKED: Device.State
    ID_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    FINGERPRINT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    APPROVED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.DeviceId
    owner: _ids_pb2.MemberId
    name: str
    kind: Device.Kind
    fingerprint: str
    state: Device.State
    approved_by: _ids_pb2.MemberId
    created_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.DeviceId, _Mapping]] = ..., owner: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., name: _Optional[str] = ..., kind: _Optional[_Union[Device.Kind, str]] = ..., fingerprint: _Optional[str] = ..., state: _Optional[_Union[Device.State, str]] = ..., approved_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
