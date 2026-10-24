import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import any_pb2 as _any_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import conversations_pb2 as _conversations_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class FileKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    FILE_KIND_UNSPECIFIED: _ClassVar[FileKind]
    FILE_KIND_IMAGE: _ClassVar[FileKind]
    FILE_KIND_VIDEO: _ClassVar[FileKind]
    FILE_KIND_AUDIO: _ClassVar[FileKind]
    FILE_KIND_PAGE: _ClassVar[FileKind]
    FILE_KIND_MODEL: _ClassVar[FileKind]
    FILE_KIND_DOCUMENT: _ClassVar[FileKind]
    FILE_KIND_TIMELINE: _ClassVar[FileKind]
    FILE_KIND_OTHER: _ClassVar[FileKind]
FILE_KIND_UNSPECIFIED: FileKind
FILE_KIND_IMAGE: FileKind
FILE_KIND_VIDEO: FileKind
FILE_KIND_AUDIO: FileKind
FILE_KIND_PAGE: FileKind
FILE_KIND_MODEL: FileKind
FILE_KIND_DOCUMENT: FileKind
FILE_KIND_TIMELINE: FileKind
FILE_KIND_OTHER: FileKind

class File(_message.Message):
    __slots__ = ("id", "name", "path", "created_at", "updated_at", "latest", "version_count", "project", "open_notes", "image", "video", "audio", "page", "model", "document", "timeline", "custom", "other", "versions")
    class Image(_message.Message):
        __slots__ = ("width", "height")
        WIDTH_FIELD_NUMBER: _ClassVar[int]
        HEIGHT_FIELD_NUMBER: _ClassVar[int]
        width: int
        height: int
        def __init__(self, width: _Optional[int] = ..., height: _Optional[int] = ...) -> None: ...
    class Video(_message.Message):
        __slots__ = ("width", "height", "duration")
        WIDTH_FIELD_NUMBER: _ClassVar[int]
        HEIGHT_FIELD_NUMBER: _ClassVar[int]
        DURATION_FIELD_NUMBER: _ClassVar[int]
        width: int
        height: int
        duration: _duration_pb2.Duration
        def __init__(self, width: _Optional[int] = ..., height: _Optional[int] = ..., duration: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...
    class Audio(_message.Message):
        __slots__ = ("duration",)
        DURATION_FIELD_NUMBER: _ClassVar[int]
        duration: _duration_pb2.Duration
        def __init__(self, duration: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...
    class Page(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Model(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Document(_message.Message):
        __slots__ = ("pages",)
        PAGES_FIELD_NUMBER: _ClassVar[int]
        pages: int
        def __init__(self, pages: _Optional[int] = ...) -> None: ...
    class Timeline(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Other(_message.Message):
        __slots__ = ()
        def __init__(self) -> None: ...
    class Custom(_message.Message):
        __slots__ = ("type", "value")
        TYPE_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        type: str
        value: _any_pb2.Any
        def __init__(self, type: _Optional[str] = ..., value: _Optional[_Union[_any_pb2.Any, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    LATEST_FIELD_NUMBER: _ClassVar[int]
    VERSION_COUNT_FIELD_NUMBER: _ClassVar[int]
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    OPEN_NOTES_FIELD_NUMBER: _ClassVar[int]
    IMAGE_FIELD_NUMBER: _ClassVar[int]
    VIDEO_FIELD_NUMBER: _ClassVar[int]
    AUDIO_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    DOCUMENT_FIELD_NUMBER: _ClassVar[int]
    TIMELINE_FIELD_NUMBER: _ClassVar[int]
    CUSTOM_FIELD_NUMBER: _ClassVar[int]
    OTHER_FIELD_NUMBER: _ClassVar[int]
    VERSIONS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.FileId
    name: str
    path: str
    created_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    latest: FileVersion
    version_count: int
    project: str
    open_notes: int
    image: File.Image
    video: File.Video
    audio: File.Audio
    page: File.Page
    model: File.Model
    document: File.Document
    timeline: File.Timeline
    custom: File.Custom
    other: File.Other
    versions: _containers.RepeatedCompositeFieldContainer[FileVersion]
    def __init__(self, id: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., name: _Optional[str] = ..., path: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., latest: _Optional[_Union[FileVersion, _Mapping]] = ..., version_count: _Optional[int] = ..., project: _Optional[str] = ..., open_notes: _Optional[int] = ..., image: _Optional[_Union[File.Image, _Mapping]] = ..., video: _Optional[_Union[File.Video, _Mapping]] = ..., audio: _Optional[_Union[File.Audio, _Mapping]] = ..., page: _Optional[_Union[File.Page, _Mapping]] = ..., model: _Optional[_Union[File.Model, _Mapping]] = ..., document: _Optional[_Union[File.Document, _Mapping]] = ..., timeline: _Optional[_Union[File.Timeline, _Mapping]] = ..., custom: _Optional[_Union[File.Custom, _Mapping]] = ..., other: _Optional[_Union[File.Other, _Mapping]] = ..., versions: _Optional[_Iterable[_Union[FileVersion, _Mapping]]] = ...) -> None: ...

class FileVersion(_message.Message):
    __slots__ = ("id", "number", "by", "at", "renditions", "caption", "notes", "page_url", "link", "timeline", "meta", "source")
    class Link(_message.Message):
        __slots__ = ("url", "label")
        URL_FIELD_NUMBER: _ClassVar[int]
        LABEL_FIELD_NUMBER: _ClassVar[int]
        url: str
        label: str
        def __init__(self, url: _Optional[str] = ..., label: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    RENDITIONS_FIELD_NUMBER: _ClassVar[int]
    CAPTION_FIELD_NUMBER: _ClassVar[int]
    NOTES_FIELD_NUMBER: _ClassVar[int]
    PAGE_URL_FIELD_NUMBER: _ClassVar[int]
    LINK_FIELD_NUMBER: _ClassVar[int]
    TIMELINE_FIELD_NUMBER: _ClassVar[int]
    META_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.FileVersionId
    number: int
    by: _ids_pb2.MemberId
    at: _timestamp_pb2.Timestamp
    renditions: _containers.RepeatedCompositeFieldContainer[Rendition]
    caption: str
    notes: int
    page_url: str
    link: FileVersion.Link
    timeline: _struct_pb2.Value
    meta: _struct_pb2.Struct
    source: _struct_pb2.Struct
    def __init__(self, id: _Optional[_Union[_ids_pb2.FileVersionId, _Mapping]] = ..., number: _Optional[int] = ..., by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., renditions: _Optional[_Iterable[_Union[Rendition, _Mapping]]] = ..., caption: _Optional[str] = ..., notes: _Optional[int] = ..., page_url: _Optional[str] = ..., link: _Optional[_Union[FileVersion.Link, _Mapping]] = ..., timeline: _Optional[_Union[_struct_pb2.Value, _Mapping]] = ..., meta: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ..., source: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class Rendition(_message.Message):
    __slots__ = ("role", "mime", "size", "sha256", "url", "width", "height", "name", "duration", "stream_url", "held_on")
    class Held(_message.Message):
        __slots__ = ("machine", "path")
        MACHINE_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        machine: _ids_pb2.MachineId
        path: str
        def __init__(self, machine: _Optional[_Union[_ids_pb2.MachineId, _Mapping]] = ..., path: _Optional[str] = ...) -> None: ...
    ROLE_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    DURATION_FIELD_NUMBER: _ClassVar[int]
    STREAM_URL_FIELD_NUMBER: _ClassVar[int]
    HELD_ON_FIELD_NUMBER: _ClassVar[int]
    role: str
    mime: str
    size: int
    sha256: str
    url: str
    width: int
    height: int
    name: str
    duration: _duration_pb2.Duration
    stream_url: str
    held_on: _containers.RepeatedCompositeFieldContainer[Rendition.Held]
    def __init__(self, role: _Optional[str] = ..., mime: _Optional[str] = ..., size: _Optional[int] = ..., sha256: _Optional[str] = ..., url: _Optional[str] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., name: _Optional[str] = ..., duration: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., stream_url: _Optional[str] = ..., held_on: _Optional[_Iterable[_Union[Rendition.Held, _Mapping]]] = ...) -> None: ...

class FileSummary(_message.Message):
    __slots__ = ("id", "name", "kind", "thumb_url", "version", "number", "main", "renditions", "page_url")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    THUMB_URL_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    MAIN_FIELD_NUMBER: _ClassVar[int]
    RENDITIONS_FIELD_NUMBER: _ClassVar[int]
    PAGE_URL_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.FileId
    name: str
    kind: str
    thumb_url: str
    version: _ids_pb2.FileVersionId
    number: int
    main: Rendition
    renditions: _containers.RepeatedCompositeFieldContainer[Rendition]
    page_url: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., name: _Optional[str] = ..., kind: _Optional[str] = ..., thumb_url: _Optional[str] = ..., version: _Optional[_Union[_ids_pb2.FileVersionId, _Mapping]] = ..., number: _Optional[int] = ..., main: _Optional[_Union[Rendition, _Mapping]] = ..., renditions: _Optional[_Iterable[_Union[Rendition, _Mapping]]] = ..., page_url: _Optional[str] = ...) -> None: ...

class NewRendition(_message.Message):
    __slots__ = ("sha256", "name", "role", "mime", "width", "height", "duration")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    DURATION_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    name: str
    role: str
    mime: str
    width: int
    height: int
    duration: _duration_pb2.Duration
    def __init__(self, sha256: _Optional[str] = ..., name: _Optional[str] = ..., role: _Optional[str] = ..., mime: _Optional[str] = ..., width: _Optional[int] = ..., height: _Optional[int] = ..., duration: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ...) -> None: ...

class Upload(_message.Message):
    __slots__ = ("id", "sha256", "size", "done", "received", "via", "part_size", "parts")
    class Via(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        VIA_UNSPECIFIED: _ClassVar[Upload.Via]
        VIA_CORE: _ClassVar[Upload.Via]
        VIA_BUCKET: _ClassVar[Upload.Via]
    VIA_UNSPECIFIED: Upload.Via
    VIA_CORE: Upload.Via
    VIA_BUCKET: Upload.Via
    class Part(_message.Message):
        __slots__ = ("number", "size", "url")
        NUMBER_FIELD_NUMBER: _ClassVar[int]
        SIZE_FIELD_NUMBER: _ClassVar[int]
        URL_FIELD_NUMBER: _ClassVar[int]
        number: int
        size: int
        url: str
        def __init__(self, number: _Optional[int] = ..., size: _Optional[int] = ..., url: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    RECEIVED_FIELD_NUMBER: _ClassVar[int]
    VIA_FIELD_NUMBER: _ClassVar[int]
    PART_SIZE_FIELD_NUMBER: _ClassVar[int]
    PARTS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.UploadId
    sha256: str
    size: int
    done: bool
    received: int
    via: Upload.Via
    part_size: int
    parts: _containers.RepeatedCompositeFieldContainer[Upload.Part]
    def __init__(self, id: _Optional[_Union[_ids_pb2.UploadId, _Mapping]] = ..., sha256: _Optional[str] = ..., size: _Optional[int] = ..., done: _Optional[bool] = ..., received: _Optional[int] = ..., via: _Optional[_Union[Upload.Via, str]] = ..., part_size: _Optional[int] = ..., parts: _Optional[_Iterable[_Union[Upload.Part, _Mapping]]] = ...) -> None: ...

class Note(_message.Message):
    __slots__ = ("id", "file", "version", "text", "timecode", "x", "y", "author", "resolved", "created_at", "updated_at", "post", "synced_at", "sync_info")
    ID_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    TIMECODE_FIELD_NUMBER: _ClassVar[int]
    X_FIELD_NUMBER: _ClassVar[int]
    Y_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    SYNCED_AT_FIELD_NUMBER: _ClassVar[int]
    SYNC_INFO_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.NoteId
    file: _ids_pb2.FileId
    version: _ids_pb2.FileVersionId
    text: str
    timecode: _duration_pb2.Duration
    x: float
    y: float
    author: _ids_pb2.MemberId
    resolved: bool
    created_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    post: _ids_pb2.PostId
    synced_at: _timestamp_pb2.Timestamp
    sync_info: _struct_pb2.Struct
    def __init__(self, id: _Optional[_Union[_ids_pb2.NoteId, _Mapping]] = ..., file: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., version: _Optional[_Union[_ids_pb2.FileVersionId, _Mapping]] = ..., text: _Optional[str] = ..., timecode: _Optional[_Union[datetime.timedelta, _duration_pb2.Duration, _Mapping]] = ..., x: _Optional[float] = ..., y: _Optional[float] = ..., author: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., resolved: _Optional[bool] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., synced_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., sync_info: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...

class FilePost(_message.Message):
    __slots__ = ("post", "thread")
    POST_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    post: _conversations_pb2.Post
    thread: _conversations_pb2.ThreadSummary
    def __init__(self, post: _Optional[_Union[_conversations_pb2.Post, _Mapping]] = ..., thread: _Optional[_Union[_conversations_pb2.ThreadSummary, _Mapping]] = ...) -> None: ...
