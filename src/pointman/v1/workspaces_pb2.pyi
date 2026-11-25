import datetime

from google.api import resource_pb2 as _resource_pb2
from google.protobuf import struct_pb2 as _struct_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from google.type import date_pb2 as _date_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class TokenKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TOKEN_KIND_UNSPECIFIED: _ClassVar[TokenKind]
    TOKEN_KIND_APP: _ClassVar[TokenKind]
    TOKEN_KIND_NODE: _ClassVar[TokenKind]
    TOKEN_KIND_AGENT: _ClassVar[TokenKind]
    TOKEN_KIND_READ: _ClassVar[TokenKind]
TOKEN_KIND_UNSPECIFIED: TokenKind
TOKEN_KIND_APP: TokenKind
TOKEN_KIND_NODE: TokenKind
TOKEN_KIND_AGENT: TokenKind
TOKEN_KIND_READ: TokenKind

class WorkspaceStatus(_message.Message):
    __slots__ = ("version", "api", "storage", "database", "time", "counts")
    class Storage(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        STORAGE_UNSPECIFIED: _ClassVar[WorkspaceStatus.Storage]
        STORAGE_LOCAL: _ClassVar[WorkspaceStatus.Storage]
        STORAGE_S3: _ClassVar[WorkspaceStatus.Storage]
    STORAGE_UNSPECIFIED: WorkspaceStatus.Storage
    STORAGE_LOCAL: WorkspaceStatus.Storage
    STORAGE_S3: WorkspaceStatus.Storage
    class Database(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        DATABASE_UNSPECIFIED: _ClassVar[WorkspaceStatus.Database]
        DATABASE_SQLITE: _ClassVar[WorkspaceStatus.Database]
        DATABASE_POSTGRES: _ClassVar[WorkspaceStatus.Database]
    DATABASE_UNSPECIFIED: WorkspaceStatus.Database
    DATABASE_SQLITE: WorkspaceStatus.Database
    DATABASE_POSTGRES: WorkspaceStatus.Database
    class Counts(_message.Message):
        __slots__ = ("files", "versions", "open_notes", "open_jobs", "bytes_stored")
        FILES_FIELD_NUMBER: _ClassVar[int]
        VERSIONS_FIELD_NUMBER: _ClassVar[int]
        OPEN_NOTES_FIELD_NUMBER: _ClassVar[int]
        OPEN_JOBS_FIELD_NUMBER: _ClassVar[int]
        BYTES_STORED_FIELD_NUMBER: _ClassVar[int]
        files: int
        versions: int
        open_notes: int
        open_jobs: int
        bytes_stored: int
        def __init__(self, files: _Optional[int] = ..., versions: _Optional[int] = ..., open_notes: _Optional[int] = ..., open_jobs: _Optional[int] = ..., bytes_stored: _Optional[int] = ...) -> None: ...
    VERSION_FIELD_NUMBER: _ClassVar[int]
    API_FIELD_NUMBER: _ClassVar[int]
    STORAGE_FIELD_NUMBER: _ClassVar[int]
    DATABASE_FIELD_NUMBER: _ClassVar[int]
    TIME_FIELD_NUMBER: _ClassVar[int]
    COUNTS_FIELD_NUMBER: _ClassVar[int]
    version: str
    api: str
    storage: WorkspaceStatus.Storage
    database: WorkspaceStatus.Database
    time: _timestamp_pb2.Timestamp
    counts: WorkspaceStatus.Counts
    def __init__(self, version: _Optional[str] = ..., api: _Optional[str] = ..., storage: _Optional[_Union[WorkspaceStatus.Storage, str]] = ..., database: _Optional[_Union[WorkspaceStatus.Database, str]] = ..., time: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., counts: _Optional[_Union[WorkspaceStatus.Counts, _Mapping]] = ...) -> None: ...

class Profile(_message.Message):
    __slots__ = ("member", "posts", "first_post_at", "last_post_at", "channels", "channels_made")
    class ChannelPosts(_message.Message):
        __slots__ = ("channel", "posts")
        CHANNEL_FIELD_NUMBER: _ClassVar[int]
        POSTS_FIELD_NUMBER: _ClassVar[int]
        channel: _refs_pb2.ChannelRef
        posts: int
        def __init__(self, channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., posts: _Optional[int] = ...) -> None: ...
    MEMBER_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    FIRST_POST_AT_FIELD_NUMBER: _ClassVar[int]
    LAST_POST_AT_FIELD_NUMBER: _ClassVar[int]
    CHANNELS_FIELD_NUMBER: _ClassVar[int]
    CHANNELS_MADE_FIELD_NUMBER: _ClassVar[int]
    member: _refs_pb2.MemberRef
    posts: int
    first_post_at: _timestamp_pb2.Timestamp
    last_post_at: _timestamp_pb2.Timestamp
    channels: _containers.RepeatedCompositeFieldContainer[Profile.ChannelPosts]
    channels_made: int
    def __init__(self, member: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., posts: _Optional[int] = ..., first_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., last_post_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., channels: _Optional[_Iterable[_Union[Profile.ChannelPosts, _Mapping]]] = ..., channels_made: _Optional[int] = ...) -> None: ...

class ApiCall(_message.Message):
    __slots__ = ("day", "method", "route", "caller", "kind", "count", "last_at")
    DAY_FIELD_NUMBER: _ClassVar[int]
    METHOD_FIELD_NUMBER: _ClassVar[int]
    ROUTE_FIELD_NUMBER: _ClassVar[int]
    CALLER_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    COUNT_FIELD_NUMBER: _ClassVar[int]
    LAST_AT_FIELD_NUMBER: _ClassVar[int]
    day: _date_pb2.Date
    method: str
    route: str
    caller: str
    kind: TokenKind
    count: int
    last_at: _timestamp_pb2.Timestamp
    def __init__(self, day: _Optional[_Union[_date_pb2.Date, _Mapping]] = ..., method: _Optional[str] = ..., route: _Optional[str] = ..., caller: _Optional[str] = ..., kind: _Optional[_Union[TokenKind, str]] = ..., count: _Optional[int] = ..., last_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class AuditEvent(_message.Message):
    __slots__ = ("at", "by", "by_kind", "app", "action", "target", "detail")
    AT_FIELD_NUMBER: _ClassVar[int]
    BY_FIELD_NUMBER: _ClassVar[int]
    BY_KIND_FIELD_NUMBER: _ClassVar[int]
    APP_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
    at: _timestamp_pb2.Timestamp
    by: _refs_pb2.MemberRef
    by_kind: TokenKind
    app: _refs_pb2.AppRef
    action: str
    target: _refs_pb2.ObjectRef
    detail: _struct_pb2.Struct
    def __init__(self, at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., by_kind: _Optional[_Union[TokenKind, str]] = ..., app: _Optional[_Union[_refs_pb2.AppRef, _Mapping]] = ..., action: _Optional[str] = ..., target: _Optional[_Union[_refs_pb2.ObjectRef, _Mapping]] = ..., detail: _Optional[_Union[_struct_pb2.Struct, _Mapping]] = ...) -> None: ...
