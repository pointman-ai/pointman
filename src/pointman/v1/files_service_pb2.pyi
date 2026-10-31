import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from pointman.v1 import common_pb2 as _common_pb2
from pointman.v1 import files_pb2 as _files_pb2
from pointman.v1 import options_pb2 as _options_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ListFilesRequest(_message.Message):
    __slots__ = ("workspace", "project", "page", "kind", "query")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    QUERY_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    project: str
    page: _common_pb2.PageRequest
    kind: _files_pb2.FileKind
    query: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., project: _Optional[str] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ..., kind: _Optional[_Union[_files_pb2.FileKind, str]] = ..., query: _Optional[str] = ...) -> None: ...

class ListFilesResponse(_message.Message):
    __slots__ = ("files", "page", "linked")
    FILES_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    files: _containers.RepeatedCompositeFieldContainer[_files_pb2.File]
    page: _common_pb2.PageInfo
    linked: _common_pb2.Linked
    def __init__(self, files: _Optional[_Iterable[_Union[_files_pb2.File, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class GetFileRequest(_message.Message):
    __slots__ = ("workspace", "file")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    file: _refs_pb2.FileRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ...) -> None: ...

class GetFileResponse(_message.Message):
    __slots__ = ("file", "linked")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file: _files_pb2.File
    linked: _common_pb2.Linked
    def __init__(self, file: _Optional[_Union[_files_pb2.File, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateFileRequest(_message.Message):
    __slots__ = ("workspace", "name", "kind", "renditions", "caption", "request_id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RENDITIONS_FIELD_NUMBER: _ClassVar[int]
    CAPTION_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    name: str
    kind: _files_pb2.FileKind
    renditions: _containers.RepeatedCompositeFieldContainer[_files_pb2.NewRendition]
    caption: str
    request_id: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., name: _Optional[str] = ..., kind: _Optional[_Union[_files_pb2.FileKind, str]] = ..., renditions: _Optional[_Iterable[_Union[_files_pb2.NewRendition, _Mapping]]] = ..., caption: _Optional[str] = ..., request_id: _Optional[str] = ...) -> None: ...

class CreateFileResponse(_message.Message):
    __slots__ = ("file", "linked")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file: _files_pb2.File
    linked: _common_pb2.Linked
    def __init__(self, file: _Optional[_Union[_files_pb2.File, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteFileRequest(_message.Message):
    __slots__ = ("workspace", "file")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    file: _refs_pb2.FileRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ...) -> None: ...

class DeleteFileResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CreateFileVersionRequest(_message.Message):
    __slots__ = ("workspace", "file", "renditions", "caption", "request_id")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    RENDITIONS_FIELD_NUMBER: _ClassVar[int]
    CAPTION_FIELD_NUMBER: _ClassVar[int]
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    file: _refs_pb2.FileRef
    renditions: _containers.RepeatedCompositeFieldContainer[_files_pb2.NewRendition]
    caption: str
    request_id: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., renditions: _Optional[_Iterable[_Union[_files_pb2.NewRendition, _Mapping]]] = ..., caption: _Optional[str] = ..., request_id: _Optional[str] = ...) -> None: ...

class CreateFileVersionResponse(_message.Message):
    __slots__ = ("file", "linked")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file: _files_pb2.File
    linked: _common_pb2.Linked
    def __init__(self, file: _Optional[_Union[_files_pb2.File, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class ListFilePostsRequest(_message.Message):
    __slots__ = ("workspace", "file", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    file: _refs_pb2.FileRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListFilePostsResponse(_message.Message):
    __slots__ = ("file_posts", "page", "linked")
    FILE_POSTS_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    file_posts: _containers.RepeatedCompositeFieldContainer[_files_pb2.FilePost]
    page: _common_pb2.PageInfo
    linked: _common_pb2.Linked
    def __init__(self, file_posts: _Optional[_Iterable[_Union[_files_pb2.FilePost, _Mapping]]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class CreateUploadRequest(_message.Message):
    __slots__ = ("workspace", "sha256", "size", "mime")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    sha256: str
    size: int
    mime: str
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., sha256: _Optional[str] = ..., size: _Optional[int] = ..., mime: _Optional[str] = ...) -> None: ...

class CreateUploadResponse(_message.Message):
    __slots__ = ("upload",)
    UPLOAD_FIELD_NUMBER: _ClassVar[int]
    upload: _files_pb2.Upload
    def __init__(self, upload: _Optional[_Union[_files_pb2.Upload, _Mapping]] = ...) -> None: ...

class CompleteUploadRequest(_message.Message):
    __slots__ = ("workspace", "upload")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    UPLOAD_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    upload: _refs_pb2.UploadRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., upload: _Optional[_Union[_refs_pb2.UploadRef, _Mapping]] = ...) -> None: ...

class CompleteUploadResponse(_message.Message):
    __slots__ = ("upload",)
    UPLOAD_FIELD_NUMBER: _ClassVar[int]
    upload: _files_pb2.Upload
    def __init__(self, upload: _Optional[_Union[_files_pb2.Upload, _Mapping]] = ...) -> None: ...

class ListNotesRequest(_message.Message):
    __slots__ = ("workspace", "file", "page")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    file: _refs_pb2.FileRef
    page: _common_pb2.PageRequest
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageRequest, _Mapping]] = ...) -> None: ...

class ListNotesResponse(_message.Message):
    __slots__ = ("notes", "linked", "page")
    NOTES_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    notes: _containers.RepeatedCompositeFieldContainer[_files_pb2.Note]
    linked: _common_pb2.Linked
    page: _common_pb2.PageInfo
    def __init__(self, notes: _Optional[_Iterable[_Union[_files_pb2.Note, _Mapping]]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ..., page: _Optional[_Union[_common_pb2.PageInfo, _Mapping]] = ...) -> None: ...

class CreateNoteRequest(_message.Message):
    __slots__ = ("workspace", "file", "text", "version", "timecode", "x", "y")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    TIMECODE_FIELD_NUMBER: _ClassVar[int]
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    file: _refs_pb2.FileRef
    text: str
    version: _refs_pb2.FileVersionRef
    timecode: _duration_pb2.Duration
    x: float
    y: float
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ..., text: _Optional[str] = ..., version: _Optional[_Union[_refs_pb2.FileVersionRef, _Mapping]] = ..., timecode: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., x: _Optional[float] = ..., y: _Optional[float] = ...) -> None: ...

class CreateNoteResponse(_message.Message):
    __slots__ = ("note", "linked")
    NOTE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    note: _files_pb2.Note
    linked: _common_pb2.Linked
    def __init__(self, note: _Optional[_Union[_files_pb2.Note, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class UpdateNoteRequest(_message.Message):
    __slots__ = ("workspace", "note", "text", "resolved")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    note: _refs_pb2.NoteRef
    text: str
    resolved: bool
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., note: _Optional[_Union[_refs_pb2.NoteRef, _Mapping]] = ..., text: _Optional[str] = ..., resolved: _Optional[bool] = ...) -> None: ...

class UpdateNoteResponse(_message.Message):
    __slots__ = ("note", "linked")
    NOTE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    note: _files_pb2.Note
    linked: _common_pb2.Linked
    def __init__(self, note: _Optional[_Union[_files_pb2.Note, _Mapping]] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...

class DeleteNoteRequest(_message.Message):
    __slots__ = ("workspace", "note")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    note: _refs_pb2.NoteRef
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., note: _Optional[_Union[_refs_pb2.NoteRef, _Mapping]] = ...) -> None: ...

class DeleteNoteResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ShareFileRequest(_message.Message):
    __slots__ = ("workspace", "path", "thread", "channel", "title", "text", "as_is", "link", "to_agent", "to_machine", "into", "wait")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    AS_IS_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    TO_AGENT_FIELD_NUMBER: _ClassVar[int]
    TO_MACHINE_FIELD_NUMBER: _ClassVar[int]
    INTO_FIELD_NUMBER: _ClassVar[int]
    WAIT_FIELD_NUMBER: _ClassVar[int]
    workspace: _refs_pb2.WorkspaceRef
    path: str
    thread: _refs_pb2.ThreadRef
    channel: _refs_pb2.ChannelRef
    title: str
    text: str
    as_is: bool
    link: str
    to_agent: _refs_pb2.MemberRef
    to_machine: _refs_pb2.MachineRef
    into: str
    wait: _duration_pb2.Duration
    def __init__(self, workspace: _Optional[_Union[_refs_pb2.WorkspaceRef, _Mapping]] = ..., path: _Optional[str] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., title: _Optional[str] = ..., text: _Optional[str] = ..., as_is: _Optional[bool] = ..., link: _Optional[str] = ..., to_agent: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., to_machine: _Optional[_Union[_refs_pb2.MachineRef, _Mapping]] = ..., into: _Optional[str] = ..., wait: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class ShareFileResponse(_message.Message):
    __slots__ = ("post", "job", "delivered_to", "via", "online", "linked")
    POST_FIELD_NUMBER: _ClassVar[int]
    JOB_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_TO_FIELD_NUMBER: _ClassVar[int]
    VIA_FIELD_NUMBER: _ClassVar[int]
    ONLINE_FIELD_NUMBER: _ClassVar[int]
    LINKED_FIELD_NUMBER: _ClassVar[int]
    post: _refs_pb2.PostRef
    job: _refs_pb2.JobRef
    delivered_to: str
    via: str
    online: bool
    linked: _common_pb2.Linked
    def __init__(self, post: _Optional[_Union[_refs_pb2.PostRef, _Mapping]] = ..., job: _Optional[_Union[_refs_pb2.JobRef, _Mapping]] = ..., delivered_to: _Optional[str] = ..., via: _Optional[str] = ..., online: _Optional[bool] = ..., linked: _Optional[_Union[_common_pb2.Linked, _Mapping]] = ...) -> None: ...
