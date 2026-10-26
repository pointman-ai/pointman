import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Secret(_message.Message):
    __slots__ = ("name", "note", "kind", "keys", "created_by", "created_at", "version", "expires_at", "expired", "access", "machines", "versions", "log")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Secret.Kind]
        KIND_VALUE: _ClassVar[Secret.Kind]
        KIND_ENV: _ClassVar[Secret.Kind]
        KIND_FILE: _ClassVar[Secret.Kind]
    KIND_UNSPECIFIED: Secret.Kind
    KIND_VALUE: Secret.Kind
    KIND_ENV: Secret.Kind
    KIND_FILE: Secret.Kind
    class Use(_message.Message):
        __slots__ = ("action", "version", "by", "machine", "detail", "at")
        class Action(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
            __slots__ = ()
            ACTION_UNSPECIFIED: _ClassVar[Secret.Use.Action]
            ACTION_STORED: _ClassVar[Secret.Use.Action]
            ACTION_SAVED: _ClassVar[Secret.Use.Action]
            ACTION_RUN: _ClassVar[Secret.Use.Action]
            ACTION_RESEALED: _ClassVar[Secret.Use.Action]
            ACTION_GRANTED: _ClassVar[Secret.Use.Action]
            ACTION_UNGRANTED: _ClassVar[Secret.Use.Action]
            ACTION_REVOKED: _ClassVar[Secret.Use.Action]
            ACTION_REVEALED: _ClassVar[Secret.Use.Action]
        ACTION_UNSPECIFIED: Secret.Use.Action
        ACTION_STORED: Secret.Use.Action
        ACTION_SAVED: Secret.Use.Action
        ACTION_RUN: Secret.Use.Action
        ACTION_RESEALED: Secret.Use.Action
        ACTION_GRANTED: Secret.Use.Action
        ACTION_UNGRANTED: Secret.Use.Action
        ACTION_REVOKED: Secret.Use.Action
        ACTION_REVEALED: Secret.Use.Action
        ACTION_FIELD_NUMBER: _ClassVar[int]
        VERSION_FIELD_NUMBER: _ClassVar[int]
        BY_FIELD_NUMBER: _ClassVar[int]
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        DETAIL_FIELD_NUMBER: _ClassVar[int]
        AT_FIELD_NUMBER: _ClassVar[int]
        action: Secret.Use.Action
        version: int
        by: _ids_pb2.MemberId
        machine: _ids_pb2.MachineId
        detail: str
        at: _timestamp_pb2.Timestamp
        def __init__(self, action: _Optional[_Union[Secret.Use.Action, str]] = ..., version: _Optional[int] = ..., by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., detail: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    NAME_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    KEYS_FIELD_NUMBER: _ClassVar[int]
    CREATED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    EXPIRED_FIELD_NUMBER: _ClassVar[int]
    ACCESS_FIELD_NUMBER: _ClassVar[int]
    MACHINES_FIELD_NUMBER: _ClassVar[int]
    VERSIONS_FIELD_NUMBER: _ClassVar[int]
    LOG_FIELD_NUMBER: _ClassVar[int]
    name: str
    note: str
    kind: Secret.Kind
    keys: _containers.RepeatedScalarFieldContainer[str]
    created_by: _ids_pb2.MemberId
    created_at: _timestamp_pb2.Timestamp
    version: int
    expires_at: _timestamp_pb2.Timestamp
    expired: bool
    access: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MemberId]
    machines: _containers.RepeatedCompositeFieldContainer[_ids_pb2.MachineId]
    versions: _containers.RepeatedCompositeFieldContainer[SecretVersion]
    log: _containers.RepeatedCompositeFieldContainer[Secret.Use]
    def __init__(self, name: _Optional[str] = ..., note: _Optional[str] = ..., kind: _Optional[_Union[Secret.Kind, str]] = ..., keys: _Optional[_Iterable[str]] = ..., created_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., version: _Optional[int] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., expired: _Optional[bool] = ..., access: _Optional[_Iterable[_Union[_ids_pb2.MemberId, _Mapping]]] = ..., machines: _Optional[_Iterable[_Union[_ids_pb2.MachineId, _Mapping]]] = ..., versions: _Optional[_Iterable[_Union[SecretVersion, _Mapping]]] = ..., log: _Optional[_Iterable[_Union[Secret.Use, _Mapping]]] = ...) -> None: ...

class SecretVersion(_message.Message):
    __slots__ = ("id", "secret", "version", "stored_by", "machine", "at", "expires_at", "status")
    class Status(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATUS_UNSPECIFIED: _ClassVar[SecretVersion.Status]
        STATUS_READING: _ClassVar[SecretVersion.Status]
        STATUS_READY: _ClassVar[SecretVersion.Status]
    STATUS_UNSPECIFIED: SecretVersion.Status
    STATUS_READING: SecretVersion.Status
    STATUS_READY: SecretVersion.Status
    ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    STORED_BY_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.SecretId
    secret: str
    version: int
    stored_by: _ids_pb2.MemberId
    machine: _ids_pb2.MachineId
    at: _timestamp_pb2.Timestamp
    expires_at: _timestamp_pb2.Timestamp
    status: SecretVersion.Status
    def __init__(self, id: _Optional[_Union[_ids_pb2.SecretId, _Mapping]] = ..., secret: _Optional[str] = ..., version: _Optional[int] = ..., stored_by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., status: _Optional[_Union[SecretVersion.Status, str]] = ...) -> None: ...

class SecretSummary(_message.Message):
    __slots__ = ("id", "secret", "version", "status", "shared", "expired")
    ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    SHARED_FIELD_NUMBER: _ClassVar[int]
    EXPIRED_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.SecretId
    secret: str
    version: int
    status: SecretVersion.Status
    shared: bool
    expired: bool
    def __init__(self, id: _Optional[_Union[_ids_pb2.SecretId, _Mapping]] = ..., secret: _Optional[str] = ..., version: _Optional[int] = ..., status: _Optional[_Union[SecretVersion.Status, str]] = ..., shared: _Optional[bool] = ..., expired: _Optional[bool] = ...) -> None: ...

class SealTarget(_message.Message):
    __slots__ = ("machine", "key")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    machine: _ids_pb2.MachineId
    key: str
    def __init__(self, machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., key: _Optional[str] = ...) -> None: ...

class Seal(_message.Message):
    __slots__ = ("machine", "sealed")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SEALED_FIELD_NUMBER: _ClassVar[int]
    machine: _ids_pb2.MachineId
    sealed: str
    def __init__(self, machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., sealed: _Optional[str] = ...) -> None: ...

class SignIn(_message.Message):
    __slots__ = ("id", "state", "job", "url", "prompt", "code", "waits", "secret", "version", "error")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[SignIn.State]
        STATE_STARTING: _ClassVar[SignIn.State]
        STATE_CODE: _ClassVar[SignIn.State]
        STATE_WAITING: _ClassVar[SignIn.State]
        STATE_OPEN: _ClassVar[SignIn.State]
        STATE_STORING: _ClassVar[SignIn.State]
        STATE_DONE: _ClassVar[SignIn.State]
        STATE_FAILED: _ClassVar[SignIn.State]
    STATE_UNSPECIFIED: SignIn.State
    STATE_STARTING: SignIn.State
    STATE_CODE: SignIn.State
    STATE_WAITING: SignIn.State
    STATE_OPEN: SignIn.State
    STATE_STORING: SignIn.State
    STATE_DONE: SignIn.State
    STATE_FAILED: SignIn.State
    ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    CODE_FIELD_NUMBER: _ClassVar[int]
    WAITS_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.SignInId
    state: SignIn.State
    job: _ids_pb2.JobId
    url: str
    prompt: str
    code: str
    waits: bool
    secret: str
    version: int
    error: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.SignInId, _Mapping]] = ..., state: _Optional[_Union[SignIn.State, str]] = ..., job: _Optional[_Union[_ids_pb2.JobId, _Mapping]] = ..., url: _Optional[str] = ..., prompt: _Optional[str] = ..., code: _Optional[str] = ..., waits: _Optional[bool] = ..., secret: _Optional[str] = ..., version: _Optional[int] = ..., error: _Optional[str] = ...) -> None: ...
