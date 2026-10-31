import datetime

from buf.validate import validate_pb2 as _validate_pb2
from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import refs_pb2 as _refs_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class Sync(_message.Message):
    __slots__ = ("id", "path", "channel", "thread", "created_by", "created_at", "include_existing", "paused", "last_synced_at")
    ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    CREATED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_EXISTING_FIELD_NUMBER: _ClassVar[int]
    PAUSED_FIELD_NUMBER: _ClassVar[int]
    LAST_SYNCED_AT_FIELD_NUMBER: _ClassVar[int]
    id: str
    path: str
    channel: _refs_pb2.ChannelRef
    thread: _refs_pb2.ThreadRef
    created_by: _refs_pb2.MemberRef
    created_at: _timestamp_pb2.Timestamp
    include_existing: bool
    paused: bool
    last_synced_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[str] = ..., path: _Optional[str] = ..., channel: _Optional[_Union[_refs_pb2.ChannelRef, _Mapping]] = ..., thread: _Optional[_Union[_refs_pb2.ThreadRef, _Mapping]] = ..., created_by: _Optional[_Union[_refs_pb2.MemberRef, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., include_existing: _Optional[bool] = ..., paused: _Optional[bool] = ..., last_synced_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class Folder(_message.Message):
    __slots__ = ("root", "path", "updated_at", "entries")
    class Entry(_message.Message):
        __slots__ = ("name", "path", "dir", "size", "modified_at", "count", "kind", "file")
        NAME_FIELD_NUMBER: _ClassVar[int]
        PATH_FIELD_NUMBER: _ClassVar[int]
        DIR_FIELD_NUMBER: _ClassVar[int]
        SIZE_FIELD_NUMBER: _ClassVar[int]
        MODIFIED_AT_FIELD_NUMBER: _ClassVar[int]
        COUNT_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        FILE_FIELD_NUMBER: _ClassVar[int]
        name: str
        path: str
        dir: bool
        size: int
        modified_at: _timestamp_pb2.Timestamp
        count: int
        kind: str
        file: _refs_pb2.FileRef
        def __init__(self, name: _Optional[str] = ..., path: _Optional[str] = ..., dir: _Optional[bool] = ..., size: _Optional[int] = ..., modified_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., count: _Optional[int] = ..., kind: _Optional[str] = ..., file: _Optional[_Union[_refs_pb2.FileRef, _Mapping]] = ...) -> None: ...
    ROOT_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    ENTRIES_FIELD_NUMBER: _ClassVar[int]
    root: str
    path: str
    updated_at: _timestamp_pb2.Timestamp
    entries: _containers.RepeatedCompositeFieldContainer[Folder.Entry]
    def __init__(self, root: _Optional[str] = ..., path: _Optional[str] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., entries: _Optional[_Iterable[_Union[Folder.Entry, _Mapping]]] = ...) -> None: ...
