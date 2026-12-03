import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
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

class Secret(_message.Message):
    __slots__ = ("name", "id", "note", "kind", "keys", "created_by", "created_at", "version", "expires_at", "expired", "access", "machines", "versions", "log")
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
        by: _refs_pb2.MemberRef
        machine: _refs_pb2.MachineRef
        detail: str
        at: _timestamp_pb2.Timestamp
        def __init__(self, action: _Optional[_Union[Secret.Use.Action, str]] = ..., version: _Optional[int] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., detail: _Optional[str] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...
    NAME_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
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
    id: str
    note: str
    kind: Secret.Kind
    keys: _containers.RepeatedScalarFieldContainer[str]
    created_by: _refs_pb2.MemberRef
    created_at: _timestamp_pb2.Timestamp
    version: int
    expires_at: _timestamp_pb2.Timestamp
    expired: bool
    access: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MemberRef]
    machines: _containers.RepeatedCompositeFieldContainer[_refs_pb2.MachineRef]
    versions: _containers.RepeatedCompositeFieldContainer[SecretVersion]
    log: _containers.RepeatedCompositeFieldContainer[Secret.Use]
    def __init__(self, name: _Optional[str] = ..., id: _Optional[str] = ..., note: _Optional[str] = ..., kind: _Optional[_Union[Secret.Kind, str]] = ..., keys: _Optional[_Iterable[str]] = ..., created_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., version: _Optional[int] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., expired: _Optional[bool] = ..., access: _Optional[_Iterable[_Union[_refs_pb2.MemberRef, _Mapping]]] = ..., machines: _Optional[_Iterable[_Union[_refs_pb2.MachineRef, _Mapping]]] = ..., versions: _Optional[_Iterable[_Union[SecretVersion, _Mapping]]] = ..., log: _Optional[_Iterable[_Union[Secret.Use, _Mapping]]] = ...) -> None: ...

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
    id: str
    secret: _refs_pb2.SecretRef
    version: int
    stored_by: _refs_pb2.MemberRef
    machine: _refs_pb2.MachineRef
    at: _timestamp_pb2.Timestamp
    expires_at: _timestamp_pb2.Timestamp
    status: SecretVersion.Status
    def __init__(self, id: _Optional[str] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., version: _Optional[int] = ..., stored_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., status: _Optional[_Union[SecretVersion.Status, str]] = ...) -> None: ...

class SecretSummary(_message.Message):
    __slots__ = ("name", "id", "version", "status", "shared", "expired")
    NAME_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    SHARED_FIELD_NUMBER: _ClassVar[int]
    EXPIRED_FIELD_NUMBER: _ClassVar[int]
    name: str
    id: str
    version: int
    status: SecretVersion.Status
    shared: bool
    expired: bool
    def __init__(self, name: _Optional[str] = ..., id: _Optional[str] = ..., version: _Optional[int] = ..., status: _Optional[_Union[SecretVersion.Status, str]] = ..., shared: _Optional[bool] = ..., expired: _Optional[bool] = ...) -> None: ...

class SecretField(_message.Message):
    __slots__ = ("name", "title", "plain", "optional")
    NAME_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    PLAIN_FIELD_NUMBER: _ClassVar[int]
    OPTIONAL_FIELD_NUMBER: _ClassVar[int]
    name: str
    title: str
    plain: bool
    optional: bool
    def __init__(self, name: _Optional[str] = ..., title: _Optional[str] = ..., plain: _Optional[bool] = ..., optional: _Optional[bool] = ...) -> None: ...

class SealTarget(_message.Message):
    __slots__ = ("machine", "key")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    key: str
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., key: _Optional[str] = ...) -> None: ...

class Seal(_message.Message):
    __slots__ = ("machine", "sealed")
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    SEALED_FIELD_NUMBER: _ClassVar[int]
    machine: _refs_pb2.MachineRef
    sealed: str
    def __init__(self, machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., sealed: _Optional[str] = ...) -> None: ...

class SignIn(_message.Message):
    __slots__ = ("id", "state", "job", "url", "prompt", "code", "waits", "secret", "version", "error", "pane", "note")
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
    class Pane(_message.Message):
        __slots__ = ("open", "target")
        OPEN_FIELD_NUMBER: _ClassVar[int]
        TARGET_FIELD_NUMBER: _ClassVar[int]
        open: str
        target: _struct_pb2.Struct
        def __init__(self, open: _Optional[str] = ..., target: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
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
    PANE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    id: str
    state: SignIn.State
    job: _refs_pb2.JobRef
    url: str
    prompt: str
    code: str
    waits: bool
    secret: _refs_pb2.SecretRef
    version: int
    error: str
    pane: SignIn.Pane
    note: str
    def __init__(self, id: _Optional[str] = ..., state: _Optional[_Union[SignIn.State, str]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., url: _Optional[str] = ..., prompt: _Optional[str] = ..., code: _Optional[str] = ..., waits: _Optional[bool] = ..., secret: _Optional[_Union[_refs_pb2.SecretRef, _Mapping]] = ..., version: _Optional[int] = ..., error: _Optional[str] = ..., pane: _Optional[_Union[SignIn.Pane, _Mapping]] = ..., note: _Optional[str] = ...) -> None: ...

class SignInSummary(_message.Message):
    __slots__ = ("id", "service", "service_name", "person", "agent", "machine", "state", "expires_at", "done_at", "account", "error")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[SignInSummary.State]
        STATE_WAITING: _ClassVar[SignInSummary.State]
        STATE_FINISHING: _ClassVar[SignInSummary.State]
        STATE_DONE: _ClassVar[SignInSummary.State]
        STATE_FAILED: _ClassVar[SignInSummary.State]
        STATE_EXPIRED: _ClassVar[SignInSummary.State]
    STATE_UNSPECIFIED: SignInSummary.State
    STATE_WAITING: SignInSummary.State
    STATE_FINISHING: SignInSummary.State
    STATE_DONE: SignInSummary.State
    STATE_FAILED: SignInSummary.State
    STATE_EXPIRED: SignInSummary.State
    ID_FIELD_NUMBER: _ClassVar[int]
    SERVICE_FIELD_NUMBER: _ClassVar[int]
    SERVICE_NAME_FIELD_NUMBER: _ClassVar[int]
    PERSON_FIELD_NUMBER: _ClassVar[int]
    AGENT_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_FIELD_NUMBER: _ClassVar[int]
    DONE_AT_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_FIELD_NUMBER: _ClassVar[int]
    ERROR_FIELD_NUMBER: _ClassVar[int]
    id: str
    service: _refs_pb2.ExtensionRef
    service_name: str
    person: _refs_pb2.MemberRef
    agent: _refs_pb2.MemberRef
    machine: _refs_pb2.MachineRef
    state: SignInSummary.State
    expires_at: _timestamp_pb2.Timestamp
    done_at: _timestamp_pb2.Timestamp
    account: str
    error: str
    def __init__(self, id: _Optional[str] = ..., service: _Optional[_Union[_refs_pb2.ExtensionRef, _Mapping]] = ..., service_name: _Optional[str] = ..., person: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., state: _Optional[_Union[SignInSummary.State, str]] = ..., expires_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., done_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., account: _Optional[str] = ..., error: _Optional[str] = ...) -> None: ...
