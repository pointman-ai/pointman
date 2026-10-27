from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class PermissionList(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PERMISSION_LIST_UNSPECIFIED: _ClassVar[PermissionList]
    PERMISSION_LIST_ALLOW: _ClassVar[PermissionList]
    PERMISSION_LIST_ASK: _ClassVar[PermissionList]
    PERMISSION_LIST_DENY: _ClassVar[PermissionList]
    PERMISSION_LIST_AUTO_MODE_ALLOW: _ClassVar[PermissionList]
    PERMISSION_LIST_AUTO_MODE_ENVIRONMENT: _ClassVar[PermissionList]
PERMISSION_LIST_UNSPECIFIED: PermissionList
PERMISSION_LIST_ALLOW: PermissionList
PERMISSION_LIST_ASK: PermissionList
PERMISSION_LIST_DENY: PermissionList
PERMISSION_LIST_AUTO_MODE_ALLOW: PermissionList
PERMISSION_LIST_AUTO_MODE_ENVIRONMENT: PermissionList

class Permission(_message.Message):
    __slots__ = ("id", "rule", "list", "machine", "file", "why", "asked_by", "state", "decided_by", "device", "result")
    class State(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STATE_UNSPECIFIED: _ClassVar[Permission.State]
        STATE_OPEN: _ClassVar[Permission.State]
        STATE_APPROVED: _ClassVar[Permission.State]
        STATE_ADDED: _ClassVar[Permission.State]
        STATE_FAILED: _ClassVar[Permission.State]
        STATE_DECLINED: _ClassVar[Permission.State]
    STATE_UNSPECIFIED: Permission.State
    STATE_OPEN: Permission.State
    STATE_APPROVED: Permission.State
    STATE_ADDED: Permission.State
    STATE_FAILED: Permission.State
    STATE_DECLINED: Permission.State
    ID_FIELD_NUMBER: _ClassVar[int]
    RULE_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    ASKED_BY_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    DECIDED_BY_FIELD_NUMBER: _ClassVar[int]
    DEVICE_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    id: str
    rule: str
    list: PermissionList
    machine: _refs_pb2.MachineRef
    file: str
    why: str
    asked_by: _refs_pb2.MemberRef
    state: Permission.State
    decided_by: _refs_pb2.MemberRef
    device: str
    result: str
    def __init__(self, id: _Optional[str] = ..., rule: _Optional[str] = ..., list: _Optional[_Union[PermissionList, str]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., file: _Optional[str] = ..., why: _Optional[str] = ..., asked_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., state: _Optional[_Union[Permission.State, str]] = ..., decided_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., device: _Optional[str] = ..., result: _Optional[str] = ...) -> None: ...

class PermissionRule(_message.Message):
    __slots__ = ("list", "rule")
    LIST_FIELD_NUMBER: _ClassVar[int]
    RULE_FIELD_NUMBER: _ClassVar[int]
    list: PermissionList
    rule: str
    def __init__(self, list: _Optional[_Union[PermissionList, str]] = ..., rule: _Optional[str] = ...) -> None: ...
