from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import syncs_pb2 as _syncs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListSyncsRequest(_message.Message):
    __slots__ = ("workspace", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListSyncsResponse(_message.Message):
    __slots__ = ("syncs", "linked", "page")
    SYNCS_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    syncs: _containers.RepeatedCompositeFieldContainer[_syncs_pb2.Sync]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, syncs: _Optional[_Iterable[_Union[_syncs_pb2.Sync, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateSyncRequest(_message.Message):
    __slots__ = ("workspace", "path", "thread", "channel", "title", "include_existing")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_EXISTING_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    path: str
    thread: _ids_pb2.ThreadId
    channel: _ids_pb2.ChannelId
    title: str
    include_existing: bool
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., path: _Optional[str] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., title: _Optional[str] = ..., include_existing: _Optional[bool] = ...) -> None: ...

class CreateSyncResponse(_message.Message):
    __slots__ = ("sync", "linked")
    SYNC_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    sync: _syncs_pb2.Sync
    linked: _common_pb2.Linked
    def __init__(self, sync: _Optional[_Union[_syncs_pb2.Sync, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteSyncRequest(_message.Message):
    __slots__ = ("workspace", "sync")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SYNC_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    sync: _ids_pb2.SyncId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., sync: _Optional[_Union[_ids_pb2.SyncId, _Mapping]] = ...) -> None: ...

class DeleteSyncResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetFolderRequest(_message.Message):
    __slots__ = ("workspace", "path")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    path: str
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., path: _Optional[str] = ...) -> None: ...

class GetFolderResponse(_message.Message):
    __slots__ = ("folder", "linked")
    FOLDER_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    folder: _syncs_pb2.Folder
    linked: _common_pb2.Linked
    def __init__(self, folder: _Optional[_Union[_syncs_pb2.Folder, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
