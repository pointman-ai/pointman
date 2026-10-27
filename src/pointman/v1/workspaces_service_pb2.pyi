from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import field_mask_pb2 as _field_mask_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from pointman.v1 import workspaces_pb2 as _workspaces_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListWorkspacesRequest(_message.Message):
    __slots__ = ("page",)
    PAGE_FIELD_NUMBER: _ClassVar[int]
    page: _common_pb2.PageRequest
    def __init__(self, page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListWorkspacesResponse(_message.Message):
    __slots__ = ("workspaces", "page")
    WORKSPACES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspaces: _containers.RepeatedCompositeFieldContainer[_conversations_pb2.Workspace]
    page: _common_pb2.PageInfo
    def __init__(self, workspaces: _Optional[_Iterable[_Union[_conversations_pb2.Workspace, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetWorkspaceRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class GetWorkspaceResponse(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _conversations_pb2.Workspace
    def __init__(self, workspace: _Optional[_Union[_conversations_pb2.Workspace, _Mapping]] = ...) -> None: ...

class UpdateWorkspaceRequest(_message.Message):
    __slots__ = ("workspace", "changes", "update_mask")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    UPDATE_MASK_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    changes: _conversations_pb2.Workspace
    update_mask: _field_mask_pb2.FieldMask
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., changes: _Optional[_Union[_conversations_pb2.Workspace, _Mapping]] = ..., update_mask: _Optional[_Union[_field_mask_pb2.FieldMask, _Mapping]] = ...) -> None: ...

class UpdateWorkspaceResponse(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _conversations_pb2.Workspace
    def __init__(self, workspace: _Optional[_Union[_conversations_pb2.Workspace, _Mapping]] = ...) -> None: ...

class GetWorkspaceStatusRequest(_message.Message):
    __slots__ = ("workspace",)
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ...) -> None: ...

class GetWorkspaceStatusResponse(_message.Message):
    __slots__ = ("workspace_status",)
    WORKSPACE_STATUS_FIELD_NUMBER: _ClassVar[int]
    workspace_status: _workspaces_pb2.WorkspaceStatus
    def __init__(self, workspace_status: _Optional[_Union[_workspaces_pb2.WorkspaceStatus, _Mapping]] = ...) -> None: ...

class ListApiCallsRequest(_message.Message):
    __slots__ = ("workspace", "days", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    DAYS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    days: int
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., days: _Optional[int] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListApiCallsResponse(_message.Message):
    __slots__ = ("api_calls", "page")
    API_CALLS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    api_calls: _containers.RepeatedCompositeFieldContainer[_workspaces_pb2.ApiCall]
    page: _common_pb2.PageInfo
    def __init__(self, api_calls: _Optional[_Iterable[_Union[_workspaces_pb2.ApiCall, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class ListAuditEventsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListAuditEventsResponse(_message.Message):
    __slots__ = ("audit_events", "linked", "page")
    AUDIT_EVENTS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    audit_events: _containers.RepeatedCompositeFieldContainer[_workspaces_pb2.AuditEvent]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, audit_events: _Optional[_Iterable[_Union[_workspaces_pb2.AuditEvent, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...
