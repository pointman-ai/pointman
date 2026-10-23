import datetime

from google.api import resource_pb2 as _resource_pb2
from google.protobuf import any_pb2 as _any_pb2
from google.protobuf import duration_pb2 as _duration_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class File(_message.Message):
    __slots__ = ("id", "name", "path", "created_at", "updated_at", "latest", "version_count", "image", "video", "audio", "page", "model", "document", "timeline", "custom", "other")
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
    IMAGE_FIELD_NUMBER: _ClassVar[int]
    VIDEO_FIELD_NUMBER: _ClassVar[int]
    AUDIO_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    MODEL_FIELD_NUMBER: _ClassVar[int]
    DOCUMENT_FIELD_NUMBER: _ClassVar[int]
    TIMELINE_FIELD_NUMBER: _ClassVar[int]
    CUSTOM_FIELD_NUMBER: _ClassVar[int]
    OTHER_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.FileId
    name: str
    path: str
    created_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    latest: FileVersion
    version_count: int
    image: File.Image
    video: File.Video
    audio: File.Audio
    page: File.Page
    model: File.Model
    document: File.Document
    timeline: File.Timeline
    custom: File.Custom
    other: File.Other
    def __init__(self, id: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., name: _Optional[str] = ..., path: _Optional[str] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., latest: _Optional[_Union[FileVersion, _Mapping]] = ..., version_count: _Optional[int] = ..., image: _Optional[_Union[File.Image, _Mapping]] = ..., video: _Optional[_Union[File.Video, _Mapping]] = ..., audio: _Optional[_Union[File.Audio, _Mapping]] = ..., page: _Optional[_Union[File.Page, _Mapping]] = ..., model: _Optional[_Union[File.Model, _Mapping]] = ..., document: _Optional[_Union[File.Document, _Mapping]] = ..., timeline: _Optional[_Union[File.Timeline, _Mapping]] = ..., custom: _Optional[_Union[File.Custom, _Mapping]] = ..., other: _Optional[_Union[File.Other, _Mapping]] = ...) -> None: ...

class FileVersion(_message.Message):
    __slots__ = ("id", "number", "by", "at", "renditions")
    ID_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    RENDITIONS_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.FileVersionId
    number: int
    by: _ids_pb2.MemberId
    at: _timestamp_pb2.Timestamp
    renditions: _containers.RepeatedCompositeFieldContainer[Rendition]
    def __init__(self, id: _Optional[_Union[_ids_pb2.FileVersionId, _Mapping]] = ..., number: _Optional[int] = ..., by: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., renditions: _Optional[_Iterable[_Union[Rendition, _Mapping]]] = ...) -> None: ...

class Rendition(_message.Message):
    __slots__ = ("role", "mime", "size", "sha256", "url", "width", "height")
    class Role(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        ROLE_UNSPECIFIED: _ClassVar[Rendition.Role]
        ROLE_ORIGINAL: _ClassVar[Rendition.Role]
        ROLE_THUMB: _ClassVar[Rendition.Role]
        ROLE_POSTER: _ClassVar[Rendition.Role]
        ROLE_PROXY: _ClassVar[Rendition.Role]
        ROLE_WAVEFORM: _ClassVar[Rendition.Role]
    ROLE_UNSPECIFIED: Rendition.Role
    ROLE_ORIGINAL: Rendition.Role
    ROLE_THUMB: Rendition.Role
    ROLE_POSTER: Rendition.Role
    ROLE_PROXY: Rendition.Role
    ROLE_WAVEFORM: Rendition.Role
    ROLE_FIELD_NUMBER: _ClassVar[int]
    MIME_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    URL_FIELD_NUMBER: _ClassVar[int]
    WIDTH_FIELD_NUMBER: _ClassVar[int]
    HEIGHT_FIELD_NUMBER: _ClassVar[int]
    role: Rendition.Role
    mime: str
    size: int
    sha256: str
    url: str
    width: int
    height: int
    def __init__(self, role: _Optional[_Union[Rendition.Role, str]] = ..., mime: _Optional[str] = ..., size: _Optional[int] = ..., sha256: _Optional[str] = ..., url: _Optional[str] = ..., width: _Optional[int] = ..., height: _Optional[int] = ...) -> None: ...

class FileSummary(_message.Message):
    __slots__ = ("id", "name", "kind", "thumb_url", "version")
    ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    THUMB_URL_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.FileId
    name: str
    kind: str
    thumb_url: str
    version: _ids_pb2.FileVersionId
    def __init__(self, id: _Optional[_Union[_ids_pb2.FileId, _Mapping]] = ..., name: _Optional[str] = ..., kind: _Optional[str] = ..., thumb_url: _Optional[str] = ..., version: _Optional[_Union[_ids_pb2.FileVersionId, _Mapping]] = ...) -> None: ...
