import datetime

from google.api import field_behavior_pb2 as _field_behavior_pb2
from google.api import resource_pb2 as _resource_pb2
from google.protobuf import timestamp_pb2 as _timestamp_pb2
from pointman.v1 import ids_pb2 as _ids_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class RecallScope(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    RECALL_SCOPE_UNSPECIFIED: _ClassVar[RecallScope]
    RECALL_SCOPE_MINE: _ClassVar[RecallScope]
    RECALL_SCOPE_BOARD: _ClassVar[RecallScope]
    RECALL_SCOPE_ALL: _ClassVar[RecallScope]
RECALL_SCOPE_UNSPECIFIED: RecallScope
RECALL_SCOPE_MINE: RecallScope
RECALL_SCOPE_BOARD: RecallScope
RECALL_SCOPE_ALL: RecallScope

class Memory(_message.Message):
    __slots__ = ("id", "kind", "text", "sources", "created_at", "updated_at")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[Memory.Kind]
        KIND_FACT: _ClassVar[Memory.Kind]
        KIND_DECISION: _ClassVar[Memory.Kind]
        KIND_PREFERENCE: _ClassVar[Memory.Kind]
        KIND_TODO: _ClassVar[Memory.Kind]
        KIND_NOTE: _ClassVar[Memory.Kind]
    KIND_UNSPECIFIED: Memory.Kind
    KIND_FACT: Memory.Kind
    KIND_DECISION: Memory.Kind
    KIND_PREFERENCE: Memory.Kind
    KIND_TODO: Memory.Kind
    KIND_NOTE: Memory.Kind
    class Source(_message.Message):
        __slots__ = ("post", "thread")
        POST_FIELD_NUMBER: _ClassVar[int]
        THREAD_FIELD_NUMBER: _ClassVar[int]
        post: _ids_pb2.PostId
        thread: _ids_pb2.ThreadId
        def __init__(self, post: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    SOURCES_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemoryId
    kind: Memory.Kind
    text: str
    sources: _containers.RepeatedCompositeFieldContainer[Memory.Source]
    created_at: _timestamp_pb2.Timestamp
    updated_at: _timestamp_pb2.Timestamp
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemoryId, _Mapping]] = ..., kind: _Optional[_Union[Memory.Kind, str]] = ..., text: _Optional[str] = ..., sources: _Optional[_Iterable[_Union[Memory.Source, _Mapping]]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ...) -> None: ...

class RecallHit(_message.Message):
    __slots__ = ("score", "lanes", "memory", "post")
    class LanesEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: int
        def __init__(self, key: _Optional[str] = ..., value: _Optional[int] = ...) -> None: ...
    SCORE_FIELD_NUMBER: _ClassVar[int]
    LANES_FIELD_NUMBER: _ClassVar[int]
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    POST_FIELD_NUMBER: _ClassVar[int]
    score: float
    lanes: _containers.ScalarMap[str, int]
    memory: Memory
    post: RecallPost
    def __init__(self, score: _Optional[float] = ..., lanes: _Optional[_Mapping[str, int]] = ..., memory: _Optional[_Union[Memory, _Mapping]] = ..., post: _Optional[_Union[RecallPost, _Mapping]] = ...) -> None: ...

class RecallPost(_message.Message):
    __slots__ = ("id", "thread", "channel", "author", "created_at", "text", "memories", "before", "after")
    class Citing(_message.Message):
        __slots__ = ("id", "kind", "text")
        ID_FIELD_NUMBER: _ClassVar[int]
        KIND_FIELD_NUMBER: _ClassVar[int]
        TEXT_FIELD_NUMBER: _ClassVar[int]
        id: _ids_pb2.MemoryId
        kind: Memory.Kind
        text: str
        def __init__(self, id: _Optional[_Union[_ids_pb2.MemoryId, _Mapping]] = ..., kind: _Optional[_Union[Memory.Kind, str]] = ..., text: _Optional[str] = ...) -> None: ...
    ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    MEMORIES_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.PostId
    thread: _ids_pb2.ThreadId
    channel: _ids_pb2.ChannelId
    author: _ids_pb2.MemberId
    created_at: _timestamp_pb2.Timestamp
    text: str
    memories: _containers.RepeatedCompositeFieldContainer[RecallPost.Citing]
    before: _containers.RepeatedCompositeFieldContainer[NearPost]
    after: _containers.RepeatedCompositeFieldContainer[NearPost]
    def __init__(self, id: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., channel: _Optional[_Union[_ids_pb2.ChannelId, _Mapping]] = ..., author: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., text: _Optional[str] = ..., memories: _Optional[_Iterable[_Union[RecallPost.Citing, _Mapping]]] = ..., before: _Optional[_Iterable[_Union[NearPost, _Mapping]]] = ..., after: _Optional[_Iterable[_Union[NearPost, _Mapping]]] = ...) -> None: ...

class NearPost(_message.Message):
    __slots__ = ("id", "author", "created_at", "text")
    ID_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.PostId
    author: _ids_pb2.MemberId
    created_at: _timestamp_pb2.Timestamp
    text: str
    def __init__(self, id: _Optional[_Union[_ids_pb2.PostId, _Mapping]] = ..., author: _Optional[_Union[_ids_pb2.MemberId, _Mapping]] = ..., created_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., text: _Optional[str] = ...) -> None: ...

class RecallNote(_message.Message):
    __slots__ = ("id", "kind", "about", "text", "thread", "posts", "updated_at", "score")
    class Kind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
        __slots__ = ()
        KIND_UNSPECIFIED: _ClassVar[RecallNote.Kind]
        KIND_DECISION: _ClassVar[RecallNote.Kind]
        KIND_CAUSE: _ClassVar[RecallNote.Kind]
        KIND_FACT: _ClassVar[RecallNote.Kind]
        KIND_STATUS: _ClassVar[RecallNote.Kind]
        KIND_OWNER: _ClassVar[RecallNote.Kind]
    KIND_UNSPECIFIED: RecallNote.Kind
    KIND_DECISION: RecallNote.Kind
    KIND_CAUSE: RecallNote.Kind
    KIND_FACT: RecallNote.Kind
    KIND_STATUS: RecallNote.Kind
    KIND_OWNER: RecallNote.Kind
    ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    ABOUT_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    THREAD_FIELD_NUMBER: _ClassVar[int]
    POSTS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_FIELD_NUMBER: _ClassVar[int]
    SCORE_FIELD_NUMBER: _ClassVar[int]
    id: _ids_pb2.MemoryId
    kind: RecallNote.Kind
    about: str
    text: str
    thread: _ids_pb2.ThreadId
    posts: _containers.RepeatedCompositeFieldContainer[_ids_pb2.PostId]
    updated_at: _timestamp_pb2.Timestamp
    score: float
    def __init__(self, id: _Optional[_Union[_ids_pb2.MemoryId, _Mapping]] = ..., kind: _Optional[_Union[RecallNote.Kind, str]] = ..., about: _Optional[str] = ..., text: _Optional[str] = ..., thread: _Optional[_Union[_ids_pb2.ThreadId, _Mapping]] = ..., posts: _Optional[_Iterable[_Union[_ids_pb2.PostId, _Mapping]]] = ..., updated_at: _Optional[_Union[datetime.datetime, _timestamp_pb2.Timestamp, _Mapping]] = ..., score: _Optional[float] = ...) -> None: ...
