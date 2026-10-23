from buf.validate import validate_pb2 as _validate_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import files_pb2 as _files_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from pointman.v1 import projects_pb2 as _projects_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListFilesRequest(_message.Message):
    __slots__ = ("workspace", "project", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    project: _projects_pb2.ProjectRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListFilesResponse(_message.Message):
    __slots__ = ("files", "page")
    FILES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    files: _containers.RepeatedCompositeFieldContainer[_files_pb2.File]
    page: _common_pb2.PageInfo
    def __init__(self, files: _Optional[_Iterable[_Union[_files_pb2.File, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class GetFileRequest(_message.Message):
    __slots__ = ("workspace", "file")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    file: _ids_pb2.FileId
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., file: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ...) -> None: ...

class CreateFileRequest(_message.Message):
    __slots__ = ("workspace", "name", "size", "mime", "project")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    workspace: _ids_pb2.WorkspaceId
    name: str
    size: int
    mime: str
    project: _projects_pb2.ProjectRef
    def __init__(self, workspace: _Optional[_Union[_ids_pb2.WorkspaceId, _Mapping]] = ..., name: _Optional[str] = ..., size: _Optional[int] = ..., mime: _Optional[str] = ..., project: _Optional[_Union[_projects_pb2.ProjectRef, _Mapping]] = ...) -> None: ...

class CreateFileResponse(_message.Message):
    __slots__ = ("file", "upload_url")
    FILE_FIELD_NUMBER: _ClassVar[int]
    UPLOAD_URL_FIELD_NUMBER: _ClassVar[int]
    file: _ids_pb2.FileId
    upload_url: str
    def __init__(self, file: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., upload_url: _Optional[str] = ...) -> None: ...

class GetFileResponse(_message.Message):
    __slots__ = ("file", "linked")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file: _files_pb2.File
    linked: _common_pb2.Linked
    def __init__(self, file: _Optional[_Union[_files_pb2.File, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
