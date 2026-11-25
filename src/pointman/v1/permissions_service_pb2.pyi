from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import permissions_pb2 as _permissions_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import signed_pb2 as _signed_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class CreatePermissionRequest(_message.Message):
    __slots__ = ("workspace", "rule", "list", "why", "machine", "channel")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    RULE_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    WHY_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    rule: str
    list: _permissions_pb2.PermissionList
    why: str
    machine: _refs_pb2.MachineRef
    channel: _refs_pb2.ChannelRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., rule: _Optional[str] = ..., list: _Optional[_Union[_permissions_pb2.PermissionList, str]] = ..., why: _Optional[str] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ...) -> None: ...

class CreatePermissionResponse(_message.Message):
    __slots__ = ("permission", "linked", "post")
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    permission: _permissions_pb2.Permission
    linked: _common_pb2.Linked
    post: _refs_pb2.PostRef
    def __init__(self, permission: _Optional[_Union[_permissions_pb2.Permission, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ...) -> None: ...

class GetPermissionRequest(_message.Message):
    __slots__ = ("workspace", "permission")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    permission: _refs_pb2.PermissionRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., permission: _Optional[_Union[_refs_pb2.PermissionRef, _Mapping]] = ...) -> None: ...

class GetPermissionResponse(_message.Message):
    __slots__ = ("permission", "linked")
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    permission: _permissions_pb2.Permission
    linked: _common_pb2.Linked
    def __init__(self, permission: _Optional[_Union[_permissions_pb2.Permission, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ApprovePermissionRequest(_message.Message):
    __slots__ = ("workspace", "permission", "signed")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    SIGNED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    permission: _refs_pb2.PermissionRef
    signed: _signed_pb2.Signed
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., permission: _Optional[_Union[_refs_pb2.PermissionRef, _Mapping]] = ..., signed: _Optional[_Union[_signed_pb2.Signed, _Mapping]] = ...) -> None: ...

class ApprovePermissionResponse(_message.Message):
    __slots__ = ("permission", "linked")
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    permission: _permissions_pb2.Permission
    linked: _common_pb2.Linked
    def __init__(self, permission: _Optional[_Union[_permissions_pb2.Permission, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeclinePermissionRequest(_message.Message):
    __slots__ = ("workspace", "permission")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    permission: _refs_pb2.PermissionRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., permission: _Optional[_Union[_refs_pb2.PermissionRef, _Mapping]] = ...) -> None: ...

class DeclinePermissionResponse(_message.Message):
    __slots__ = ("permission", "linked")
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    permission: _permissions_pb2.Permission
    linked: _common_pb2.Linked
    def __init__(self, permission: _Optional[_Union[_permissions_pb2.Permission, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListPermissionRulesRequest(_message.Message):
    __slots__ = ("workspace", "machine")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    machine: _refs_pb2.MachineRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ...) -> None: ...

class ListPermissionRulesResponse(_message.Message):
    __slots__ = ("permission_rules", "machine", "file")
    PERMISSION_RULES_FIELD_NUMBER: _ClassVar[int]
    MACHINE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    permission_rules: _containers.RepeatedCompositeFieldContainer[_permissions_pb2.PermissionRule]
    machine: _refs_pb2.MachineRef
    file: str
    def __init__(self, permission_rules: _Optional[_Iterable[_Union[_permissions_pb2.PermissionRule, _Mapping]]] = ..., machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., file: _Optional[str] = ...) -> None: ...
